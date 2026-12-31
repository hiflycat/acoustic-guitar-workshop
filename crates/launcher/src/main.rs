//! Native macOS front end for the adjacent offline conversion engine.
mod controls;
mod corrections;
mod editor;
mod smoke;
mod view;
mod workflow;

use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::CString;
use std::io::BufReader;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::{env, fs, thread};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    MainThreadMarker, NSArray, NSNotification, NSObject, NSObjectProtocol, NSString, NSURL,
    ns_string,
};
use objc2_uniform_type_identifiers::UTType;

use view::View;
use workflow::{Batch, Capabilities, EXTENSIONS, Inputs, Progress, name};

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Checking,
    Idle,
    Choosing,
    Running,
}

#[derive(Clone)]
enum Picker {
    Sources,
    Chart,
    Destination(Inputs),
}

struct Session {
    root: PathBuf,
    view: OnceCell<View>,
    phase: Cell<Phase>,
    stems: Cell<bool>,
    waiting: RefCell<Vec<PathBuf>>,
    lyric: RefCell<Option<PathBuf>>,
    destination: RefCell<PathBuf>,
    batch: RefCell<Batch>,
    child: RefCell<Option<Child>>,
    quitting: Cell<bool>,
}

// Worker threads transfer owned Rust values only. Reacquire the delegate
// on the main queue, including when a sheet or drag operation has just ended.
fn on_main(f: impl FnOnce(&Workshop) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        let mtm = MainThreadMarker::new().unwrap();
        if let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() {
            let object: &AnyObject = (*delegate).as_ref();
            if let Some(workshop) = object.downcast_ref::<Workshop>() {
                f(workshop);
            }
        }
    });
}

fn local_files(urls: &NSArray<NSURL>) -> Vec<PathBuf> {
    urls.iter()
        .filter(|url| url.isFileURL())
        .filter_map(|url| url.to_file_path())
        .collect()
}

fn open(path: &Path) {
    if let Some(url) = NSURL::from_path(path, path.is_dir(), None) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn engine(root: &Path) -> Command {
    let mut command = Command::new(root.join("转换.command"));
    command
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    command
}

fn terminate_child(child: &Child) {
    // SAFETY: This is our unreaped child. Its PID cannot be reused until
    // finish() waits for it. SIGTERM lets the CLI unwind staging.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
}

fn writable(folder: &Path) -> bool {
    folder.is_dir()
        && CString::new(folder.as_os_str().as_bytes()).is_ok_and(|s| {
            // SAFETY: s is a valid NUL-terminated path for the duration of access().
            unsafe { libc::access(s.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
        })
}

define_class!(
    // SAFETY: Main-thread NSObject implementing the AppKit protocols below.
    // main retains the delegate until the application event loop ends.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GWWorkshop"]
    #[ivars = Session]
    struct Workshop;

    unsafe impl NSObjectProtocol for Workshop {}
    unsafe impl NSApplicationDelegate for Workshop {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _: &NSNotification) {
            let app = NSApplication::sharedApplication(self.mtm());
            self.install_menu(&app);
            self.setup(&app);
            self.ui().window.makeKeyAndOrderFront(None);
            // Also activates unbundled builds on macOS 13.
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            let root = self.ivars().root.clone();
            thread::spawn(move || {
                let result = engine(&root).arg("--check").output().ok()
                    .filter(|output| output.status.success())
                    .and_then(|output| serde_json::from_slice(&output.stdout).ok());
                on_main(move |app| app.checked(result));
            });
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            if let Some(ui) = self.ivars().view.get() {
                ui.window.makeKeyAndOrderFront(None);
            }
            self.receive(local_files(urls));
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn close(&self, _: &NSApplication) -> bool { true }

        #[unsafe(method(applicationShouldTerminate:))]
        fn terminate(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            if self.ivars().phase.get() == Phase::Running {
                self.ivars().quitting.set(true);
                self.stop();
                NSApplicationTerminateReply::TerminateLater
            } else {
                NSApplicationTerminateReply::TerminateNow
            }
        }
    }

    unsafe impl NSControlTextEditingDelegate for Workshop {}
    unsafe impl NSTableViewDataSource for Workshop {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn row_count(&self, _: &NSTableView) -> isize {
            self.ivars().batch.borrow().jobs.len() as isize
        }
    }

    unsafe impl NSTableViewDelegate for Workshop {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn row_view(&self, _: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            controls::column_index(column).and_then(|i|
                self.ui().tasks.cell(&self.ivars().batch.borrow(), i, row as usize))
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _: &NSNotification) {
            self.ui().tasks.selection(&self.ivars().batch.borrow(), self.available());
        }
    }

    impl Workshop {
        #[unsafe(method(selectFiles:))]
        fn choose(&self, _: &AnyObject) { self.select_files(); }

        #[unsafe(method(editChart:))]
        fn correct(&self, _: &AnyObject) {
            if self.available() { self.pick(Picker::Chart); }
        }

        #[unsafe(method(exportFull:))]
        fn export_full(&self, _: &AnyObject) {
            if self.available() && self.ivars().batch.borrow().can_export_full() {
                self.ui().whole_song();
                let inputs = self.ivars().batch.borrow().inputs.clone();
                self.begin(inputs);
            }
        }

        #[unsafe(method(settingsChanged:))]
        fn settings_changed(&self, _: &AnyObject) {
            self.refresh_settings();
        }

        #[unsafe(method(stopBatch:))]
        fn cancel(&self, _: &AnyObject) { self.stop(); }

        #[unsafe(method(showJobs:))]
        fn tasks(&self, _: &AnyObject) {
            self.ui().tasks.show(&self.ivars().batch.borrow(), self.available());
        }

        #[unsafe(method(retrySelection:))]
        fn retry(&self, _: &AnyObject) {
            if let Some(i) = self.ui().tasks.selected() && self.available()
                && self.ivars().batch.borrow().jobs.get(i).is_some_and(|job| job.state.retryable()) {
                let inputs = self.ivars().batch.borrow().inputs.clone();
                let folder = self.ivars().destination.borrow().clone();
                self.launch(inputs, folder, Some(i));
            }
        }

        #[unsafe(method(openSelection:))]
        fn open_selection(&self, _: &AnyObject) {
            let batch = self.ivars().batch.borrow();
            if let Some(folder) = self.ui().tasks.selected().and_then(|i| batch.jobs.get(i))
                .and_then(|job| job.folder.as_ref()) {
                open(folder);
            }
        }

        #[unsafe(method(listen:))]
        fn listen(&self, _: &AnyObject) { self.open_result("-木吉他演奏.mp3"); }

        #[unsafe(method(readScore:))]
        fn score(&self, _: &AnyObject) { self.open_result("-吉他谱.pdf"); }

        #[unsafe(method(guide:))]
        fn guide(&self, _: &AnyObject) { open(&self.ivars().root.join("使用说明.md")); }

        #[unsafe(method(reveal:))]
        fn reveal(&self, _: &AnyObject) {
            open(self.ivars().batch.borrow().reveal(&self.ivars().destination.borrow()));
        }
    }
);

impl Workshop {
    fn new(mtm: MainThreadMarker, root: PathBuf) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Session {
            destination: RefCell::new(root.join("exports")),
            root,
            view: OnceCell::new(),
            phase: Cell::new(Phase::Checking),
            stems: Cell::new(false),
            waiting: RefCell::default(),
            lyric: RefCell::default(),
            batch: RefCell::default(),
            child: RefCell::default(),
            quitting: Cell::new(false),
        });
        // SAFETY: Standard NSObject initializer.
        unsafe { msg_send![super(this), init] }
    }

    fn ui(&self) -> &View {
        self.ivars()
            .view
            .get()
            .expect("window initialized at launch")
    }

    fn setup(&self, app: &NSApplication) {
        let aqua = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua });
        app.setAppearance(aqua.as_deref());
        let ui = self
            .ivars()
            .view
            .get_or_init(|| View::new(self.mtm(), self));
        // SAFETY: Install the weak delegate only after all views exist, as
        // the table can synchronously ask for rows during setup.
        unsafe {
            ui.tasks
                .table
                .setDelegate(Some(ProtocolObject::from_ref(self)));
            ui.tasks
                .table
                .setDataSource(Some(ProtocolObject::from_ref(self)));
        }
    }

    fn install_menu(&self, app: &NSApplication) {
        let mtm = self.mtm();
        let bar = NSMenu::new(mtm);
        let root = NSMenuItem::new(mtm);
        bar.addItem(&root);
        let items = NSMenu::new(mtm);
        root.setSubmenu(Some(&items));
        // SAFETY: Each selector has the standard one-sender AppKit signature.
        unsafe {
            for (title, action, key) in [
                ("选择音频…", sel!(selectFiles:), "o"),
                ("查看成品", sel!(reveal:), "r"),
                ("使用说明", sel!(guide:), "?"),
            ] {
                items
                    .addItemWithTitle_action_keyEquivalent(
                        &NSString::from_str(title),
                        Some(action),
                        &NSString::from_str(key),
                    )
                    .setTarget(Some(self));
            }
            items.addItem(&NSMenuItem::separatorItem(mtm));
            items.addItemWithTitle_action_keyEquivalent(
                ns_string!("隐藏木吉他工坊"),
                Some(sel!(hide:)),
                ns_string!("h"),
            );
            items.addItemWithTitle_action_keyEquivalent(
                ns_string!("退出木吉他工坊"),
                Some(sel!(terminate:)),
                ns_string!("q"),
            );
            // Route standard edit commands through the field editor.
            let edit_item = NSMenuItem::new(mtm);
            bar.addItem(&edit_item);
            let edit = NSMenu::new(mtm);
            edit.setTitle(ns_string!("编辑"));
            edit_item.setSubmenu(Some(&edit));
            for (title, action, key) in [
                ("撤销", sel!(undo:), "z"),
                ("剪切", sel!(cut:), "x"),
                ("拷贝", sel!(copy:), "c"),
                ("粘贴", sel!(paste:), "v"),
                ("全选", sel!(selectAll:), "a"),
            ] {
                edit.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::from_str(key),
                );
            }
        }
        app.setMainMenu(Some(&bar));
    }

    fn available(&self) -> bool {
        self.ivars().phase.get() == Phase::Idle
    }

    fn checked(&self, caps: Option<Capabilities>) {
        self.ivars().stems.set(caps.is_some_and(|c| c.stems));
        self.ivars().phase.set(Phase::Idle);
        self.ui().checked(caps);
        self.refresh_settings();
        self.drain();
    }

    fn refresh_settings(&self) {
        self.ui().enable(self.available(), self.ivars().stems.get());
        if self.available() && self.ivars().batch.borrow().latest.is_none() {
            self.ui().describe();
        }
    }

    fn select_files(&self) {
        if self.available() {
            self.pick(Picker::Sources);
        }
    }

    fn pick(&self, purpose: Picker) {
        let state = self.ivars();
        state.phase.set(Phase::Choosing);
        self.ui().tasks.selection(&state.batch.borrow(), false);
        let panel = NSOpenPanel::openPanel(self.mtm());
        let directory = matches!(purpose, Picker::Destination(_));
        panel.setCanChooseFiles(!directory);
        panel.setCanChooseDirectories(directory);
        panel.setCanCreateDirectories(directory);
        panel.setAllowsMultipleSelection(matches!(purpose, Picker::Sources));
        let types = |extensions: &[&str]| {
            let list: Vec<_> = extensions
                .iter()
                .filter_map(|ext| UTType::typeWithFilenameExtension(&NSString::from_str(ext)))
                .collect();
            panel.setAllowedContentTypes(&NSArray::from_retained_slice(&list));
        };
        match &purpose {
            Picker::Sources => {
                types(EXTENSIONS);
                panel.setPrompt(Some(ns_string!("下一步")));
                panel.setMessage(Some(ns_string!(
                    "选择音频或编配.json，可同时选 LRC 歌词。下一步选择导出目录。"
                )));
            }
            Picker::Chart => {
                types(&["json"]);
                panel.setPrompt(Some(ns_string!("校正编配")));
                panel.setMessage(Some(ns_string!(
                    "选择编配 JSON。校正后另存到新的歌曲文件夹。"
                )));
                let batch = state.batch.borrow();
                let url = batch
                    .latest
                    .as_ref()
                    .and_then(|o| NSURL::from_directory_path(&o.folder))
                    .or_else(|| NSURL::from_directory_path(&*state.destination.borrow()));
                panel.setDirectoryURL(url.as_deref());
            }
            Picker::Destination(inputs) => {
                panel.setTitle(Some(ns_string!("选择导出目录")));
                panel.setPrompt(Some(ns_string!("导出到这里")));
                panel.setDirectoryURL(
                    NSURL::from_directory_path(&*state.destination.borrow()).as_deref(),
                );
                let message = match inputs.sources.len() {
                    1 => "选择导出目录。工坊会在这里创建以曲名命名的文件夹。".into(),
                    n => format!("为这 {n} 首选择导出目录。每首会保存到单独的文件夹。"),
                };
                panel.setMessage(Some(&NSString::from_str(&message)));
            }
        }
        let sheet = panel.clone();
        let completion = RcBlock::new(move |response| {
            let paths = if response == NSModalResponseOK {
                local_files(&sheet.URLs())
            } else {
                vec![]
            };
            let purpose = purpose.clone();
            on_main(move |app| app.picked(purpose, paths));
        });
        panel.beginSheetModalForWindow_completionHandler(&self.ui().window, &completion);
    }

    fn picked(&self, purpose: Picker, paths: Vec<PathBuf>) {
        let state = self.ivars();
        state.phase.set(Phase::Idle);
        match purpose {
            Picker::Sources => self.receive(paths),
            Picker::Chart => {
                if let Some(path) = paths.into_iter().next() {
                    state.phase.set(Phase::Choosing);
                    let result = editor::edit(self.mtm(), &path);
                    state.phase.set(Phase::Idle);
                    match result {
                        Ok(Some(edits)) => {
                            self.ui().whole_song();
                            self.begin(Inputs {
                                sources: vec![path],
                                lyrics: vec![],
                                edits,
                            });
                        }
                        Ok(None) => {}
                        Err(problem) => self.alert(problem),
                    }
                }
            }
            Picker::Destination(inputs) => {
                if let Some(folder) = paths.into_iter().next() {
                    self.launch(inputs, folder, None);
                } else if state.lyric.take().is_some() {
                    self.ui().idle(&state.batch.borrow());
                }
            }
        }
        self.ui()
            .tasks
            .selection(&state.batch.borrow(), self.available());
        self.drain();
    }

    fn receive(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let state = self.ivars();
        if !self.available() {
            state.waiting.borrow_mut().extend(paths);
            if state.phase.get() == Phase::Running {
                self.ui().queued();
            }
            return;
        }
        let mut inputs = Inputs::split(paths);
        if inputs.sources.is_empty() {
            if let [path] = &inputs.lyrics[..] {
                self.ui().pending_lyric(&name(path));
                state.lyric.replace(Some(path.clone()));
                self.refresh_settings();
            } else {
                self.alert("批量加词时，请把同名歌词和对应的音频一起拖入。");
            }
        } else {
            inputs.attach_pending(state.lyric.borrow().clone());
            self.begin(inputs);
        }
    }

    fn drain(&self) {
        if self.available() {
            self.receive(self.ivars().waiting.take());
        }
    }

    fn begin(&self, inputs: Inputs) {
        if let Err(problem) =
            self.ui()
                .settings()
                .arguments(&inputs, &self.ivars().destination.borrow(), None)
        {
            self.alert(problem);
            return;
        }
        self.pick(Picker::Destination(inputs));
    }

    fn launch(&self, inputs: Inputs, folder: PathBuf, retry: Option<usize>) {
        if !writable(&folder) {
            self.alert("无法写入此目录，请选择其他导出目录。");
            return;
        }
        let settings = self.ui().settings();
        let args = match settings.arguments(&inputs, &folder, retry) {
            Ok(args) => args,
            Err(problem) => {
                self.alert(problem);
                return;
            }
        };
        let state = self.ivars();
        let mut child = match engine(&state.root).args(args).spawn() {
            Ok(child) => child,
            Err(err) => {
                self.alert(&format!(
                    "无法打开转换引擎。请保留工坊文件夹和运行环境。\n{err}"
                ));
                return;
            }
        };
        let stdout = child.stdout.take().expect("engine stdout is piped");
        state.child.replace(Some(child));
        state.phase.set(Phase::Running);
        state.lyric.take();
        state.destination.replace(folder);
        if let Some(index) = retry {
            state
                .batch
                .borrow_mut()
                .begin_retry(index, settings.preview.is_some());
        } else {
            state
                .batch
                .replace(Batch::new(inputs, settings.preview.is_some()));
        }
        let batch = state.batch.borrow();
        let ui = self.ui();
        ui.running(
            &batch,
            retry.unwrap_or_default(),
            &state.destination.borrow(),
        );
        if batch.jobs.len() > 1 {
            ui.tasks.show(&batch, false);
        } else {
            ui.tasks.reload(&batch, None, false);
        }
        thread::spawn(move || {
            workflow::read_progress(BufReader::new(stdout), |msg| {
                on_main(move |app| app.update(msg));
            });
            // Submitted on the same queue after all progress records.
            on_main(|app| app.finish());
        });
    }

    fn update(&self, event: Progress) {
        let index = self.ivars().batch.borrow_mut().update(event);
        if let Some(index) = index {
            let batch = self.ivars().batch.borrow();
            self.ui().progress(&batch, index);
            self.ui().tasks.reload(&batch, Some(index), false);
        }
    }

    fn stop(&self) {
        let state = self.ivars();
        if state.batch.borrow().stopped {
            return;
        }
        if let Some(child) = state.child.borrow().as_ref() {
            terminate_child(child);
            state.batch.borrow_mut().stopped = true;
            self.ui().stopping();
        }
    }

    fn finish(&self) {
        let state = self.ivars();
        let Some(mut child) = state.child.take() else {
            return;
        };
        let ok = child.wait().is_ok_and(|status| status.success());
        state.phase.set(Phase::Idle);
        if state.quitting.get() {
            NSApplication::sharedApplication(self.mtm()).replyToApplicationShouldTerminate(true);
            return;
        }
        let report = state.batch.borrow_mut().finish(ok);
        if state.batch.borrow().stopped {
            state.waiting.take();
        }
        let ui = self.ui();
        ui.idle(&state.batch.borrow());
        ui.enable(true, state.stems.get());
        ui.status(&report.title, &report.detail);
        ui.tasks.reload(&state.batch.borrow(), None, true);
        if let Some(message) = report.error {
            self.alert(&message);
        }
        self.drain();
    }

    fn open_result(&self, suffix: &str) {
        let batch = self.ivars().batch.borrow();
        if let Some(out) = &batch.latest
            && let Ok(files) = fs::read_dir(&out.folder)
            && let Some(file) = files
                .flatten()
                .find(|file| file.file_name().to_string_lossy().ends_with(suffix))
        {
            open(&file.path());
        }
    }

    fn alert(&self, problem: &str) {
        self.ivars().phase.set(Phase::Choosing);
        let dialog = NSAlert::new(self.mtm());
        dialog.setMessageText(ns_string!("转换未完成"));
        dialog.setInformativeText(&NSString::from_str(problem));
        dialog.addButtonWithTitle(ns_string!("知道了"));
        dialog.runModal();
        self.ivars().phase.set(Phase::Idle);
        on_main(|app| app.drain());
    }
}

fn project_root(executable: &Path) -> PathBuf {
    // .../GuitarWorkshop.app/Contents/MacOS/GuitarWorkshop
    if let Some(bundle) = executable.ancestors().nth(3)
        && workflow::has_extension(bundle, "app")
        && let Some(root) = bundle.parent()
    {
        return root.to_owned();
    }
    executable.parent().unwrap_or(Path::new(".")).to_owned()
}

fn main() {
    autoreleasepool(|_| {
        let mtm = MainThreadMarker::new().unwrap();
        let app = NSApplication::sharedApplication(mtm);
        let root = project_root(&env::current_exe().expect("application executable path"));
        let delegate = Workshop::new(mtm, root);
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        if env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--smoke-test")
        {
            app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
            smoke::run(&app, &delegate);
            return;
        }
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        app.run();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn the_engine_script_sits_next_to_the_bundle() {
        let path = Path::new("/本地 项目/GuitarWorkshop.app/Contents/MacOS/GuitarWorkshop");
        let command = engine(&project_root(path));
        assert_eq!(command.get_program(), "/本地 项目/转换.command");
        assert_eq!(command.get_current_dir(), Some(Path::new("/本地 项目")));
    }

    #[test]
    fn stop_sends_sigterm_to_the_child() {
        // A pipe with no input gives a deterministic, idle synthetic worker.
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let _writer = child.stdin.take().unwrap();
        terminate_child(&child);
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
    }
}
