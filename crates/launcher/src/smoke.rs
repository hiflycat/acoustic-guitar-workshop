//! `GuitarWorkshop --smoke-test` exercises the AppKit bridge on the main
//! thread, with activation prohibited. No panels, conversions or user files.
use super::*;
use objc2_foundation::{NSDictionary, NSIndexSet};
use workflow::Export;

pub fn draw(page: &NSView, name: &str) {
    page.layoutSubtreeIfNeeded();
    page.displayIfNeeded();
    let bounds = page.bounds();
    let bitmap = page.bitmapImageRepForCachingDisplayInRect(bounds).unwrap();
    page.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
    if let Some(directory) = env::var_os("GW_SMOKE_DIR") {
        // SAFETY: The default PNG representation takes an empty options dictionary.
        let png = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        }
        .unwrap();
        fs::write(
            PathBuf::from(directory).join(format!("{name}.png")),
            png.to_vec(),
        )
        .unwrap();
    }
}

pub fn run(app: &NSApplication, delegate: &Workshop) {
    delegate.setup(app);
    let state = delegate.ivars();
    let ui = delegate.ui();
    let page = ui.window.contentView().unwrap();
    let caps = Capabilities {
        ffmpeg: true,
        ffprobe: true,
        samples: true,
        stems: true,
        mps: true,
    };
    delegate.checked(Some(caps));
    assert_eq!(ui.settings().export, Export::Both);
    assert!(!ui.settings().cpu && !ui.settings().quick);
    draw(&page, "start");

    ui.smoke_select_preview();
    let files = Inputs::split(vec![
        "练习.wav".into(),
        "练习二.wav".into(),
        "练习.lrc".into(),
    ]);
    delegate.receive(vec!["练习.lrc".into()]);
    assert!(state.lyric.borrow().is_some());
    state.phase.set(Phase::Choosing);
    delegate.picked(Picker::Destination(files.clone()), vec![]);
    assert!(
        delegate.available() && state.child.borrow().is_none() && state.lyric.borrow().is_none()
    );

    state.phase.set(Phase::Running);
    state.batch.replace(Batch::new(files, true));
    ui.running(&state.batch.borrow(), 0, Path::new("/练习"));
    ui.tasks.reload(&state.batch.borrow(), None, false);
    let progress = r#"{"current":1,"percent":50,"text":"安排指法、把位和强弱"}"#;
    delegate.update(serde_json::from_str(progress).unwrap());
    draw(&page, "working");
    let records = r#"{"current":1,"percent":100,"text":"双吉他谱 1 页","song":"练习","folder":"/练习/练习","tab":true,"audio":true}
        {"current":2,"percent":0,"text":"未识别到旋律","error":true}"#;
    workflow::read_progress(records.as_bytes(), |msg| delegate.update(msg));
    let report = state.batch.borrow_mut().finish(false);
    state.phase.set(Phase::Idle);
    ui.enable(true, true);
    ui.idle(&state.batch.borrow());
    ui.status(&report.title, &report.detail);
    ui.tasks.reload(&state.batch.borrow(), None, true);
    ui.tasks
        .table
        .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(1), false);
    ui.smoke_check_outputs();
    draw(&page, "preview");
    draw(&ui.tasks.panel.contentView().unwrap(), "tasks");

    ui.whole_song();
    assert!(ui.settings().preview.is_none());
    state.batch.replace(Batch::default());
    ui.idle(&state.batch.borrow());
    delegate.checked(Some(Capabilities {
        ffmpeg: true,
        ..Capabilities::default()
    }));
    assert_eq!(ui.settings().export, Export::Score);
    assert!(ui.settings().quick && !ui.settings().flac);
    draw(&page, "minimal");
    editor::smoke_test(&page);
    assert!(!ui.window.isVisible() && !ui.tasks.panel.isVisible());
    println!(
        "verified: hidden AppKit controls, destination cancellation, preview, jobs and editor"
    );
}
