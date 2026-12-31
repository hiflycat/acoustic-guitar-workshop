use std::cell::RefCell;
use std::path::Path;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSObject, NSObjectProtocol, NSString, ns_string,
};

use crate::controls::*;
use crate::corrections::Corrections;
use crate::workflow::name;

struct EditorViews {
    chart: RefCell<Corrections>,
    page: Retained<NSView>,
    table: Retained<NSTableView>,
    part: Retained<NSSegmentedControl>,
    tempo: Retained<NSTextField>,
    help: Retained<NSTextField>,
}

// Greater than the maximum number of rows in either part. A field keeps
// its part and index even when a segment switches during text editing.
const PART_STRIDE: usize = 20_000;

define_class!(
    // SAFETY: Main-thread NSObject delegate. The modal editor owns every
    // view whose delegate or action target is set to it.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GWChartEditor"]
    #[ivars = EditorViews]
    struct Editor;

    unsafe impl NSObjectProtocol for Editor {}
    unsafe impl NSTextFieldDelegate for Editor {}
    unsafe impl NSControlTextEditingDelegate for Editor {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, notification: &NSNotification) {
            if let Some(field) = notification.object().and_then(|obj| obj.downcast::<NSTextField>().ok()) {
                self.store(&field);
            }
        }
    }

    unsafe impl NSTableViewDataSource for Editor {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn row_count(&self, _: &NSTableView) -> isize {
            self.ivars().chart.borrow().rows[self.part()].len() as isize
        }
    }

    unsafe impl NSTableViewDelegate for Editor {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn row_view(&self, _: &NSTableView, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            column_index(column).and_then(|i| self.cell(i, row as usize))
                .map(|field| field.into_super().into_super())
        }
    }

    impl Editor {
        #[unsafe(method(switchPart:))]
        fn switch_part(&self, _: &AnyObject) {
            self.refresh();
        }
    }
);

impl Editor {
    fn new(mtm: MainThreadMarker, chart: Corrections) -> Retained<Self> {
        let page = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 460.0, 370.0));
        let part = segments(
            &page,
            rect(0.0, 332.0, 225.0, 34.0),
            "校正内容",
            &["逐拍和弦", "旋律音高"],
        );
        part.setEnabled_forSegment(!chart.rows[1].is_empty(), 1);
        label(&page, "速度 BPM", rect(255.0, 336.0, 82.0, 22.0), 13.0, INK);
        let tempo = field(
            &page,
            rect(342.0, 334.0, 114.0, 29.0),
            "编配速度 BPM",
            "20–320",
        );
        tempo.setStringValue(&NSString::from_str(&chart.bpm.to_string()));
        let help = label(&page, "", rect(0.0, 297.0, 460.0, 22.0), 12.0, QUIET);
        let table = table(
            &page,
            rect(0.0, 30.0, 460.0, 260.0),
            &[
                ("序号", 62.0),
                ("起点（秒）", 112.0),
                ("原值", 111.0),
                ("修改为", 120.0),
            ],
        );
        label(
            &page,
            "调速会同步移动节拍、旋律和歌词。导出副本，保留原文件。",
            rect(0.0, 1.0, 460.0, 20.0),
            12.0,
            QUIET,
        );
        let this = Self::alloc(mtm).set_ivars(EditorViews {
            chart: RefCell::new(chart),
            page,
            table,
            part,
            tempo,
            help,
        });
        // SAFETY: NSObject init and weak table delegates with matching protocols.
        let editor: Retained<Self> = unsafe { msg_send![super(this), init] };
        target(&editor.ivars().part, &editor, sel!(switchPart:));
        unsafe {
            editor
                .ivars()
                .table
                .setDataSource(Some(ProtocolObject::from_ref(&*editor)));
            editor
                .ivars()
                .table
                .setDelegate(Some(ProtocolObject::from_ref(&*editor)));
        }
        editor.refresh();
        editor
    }

    fn part(&self) -> usize {
        usize::from(self.ivars().part.selectedSegment() == 1)
    }

    fn refresh(&self) {
        let v = self.ivars();
        if let Some(window) = v.page.window() {
            window.makeFirstResponder(None);
        }
        text(
            &v.help,
            if self.part() == 0 {
                "输入和弦，如 C、F#m、Bb、G7、Am7。用 - 表示休止。"
            } else {
                "输入 MIDI 音高 40 至 78。加 1 升高半音，减 1 降低半音。"
            },
        );
        v.table.reloadData();
        if v.table.numberOfRows() > 0 {
            v.table.scrollRowToVisible(0);
        }
    }

    fn cell(&self, column: usize, index: usize) -> Option<Retained<NSTextField>> {
        let part = self.part();
        let chart = self.ivars().chart.borrow();
        let row = chart.rows[part].get(index)?;
        let title = match column {
            0 => (index + 1).to_string(),
            1 => format!("{:.3}", row.time),
            2 => row.original.clone(),
            3 => {
                let field =
                    NSTextField::textFieldWithString(&NSString::from_str(&row.change), self.mtm());
                field.setPlaceholderString(Some(&NSString::from_str(&row.original)));
                field.setTag((part * PART_STRIDE + index) as isize);
                let title = format!("第 {} {}", index + 1, ["拍和弦", "个旋律音高"][part]);
                field.setAccessibilityLabel(Some(&NSString::from_str(&title)));
                // SAFETY: This editor implements NSTextFieldDelegate.
                unsafe { field.setDelegate(Some(ProtocolObject::from_ref(self))) };
                return Some(field);
            }
            _ => return None,
        };
        Some(NSTextField::labelWithString(
            &NSString::from_str(&title),
            self.mtm(),
        ))
    }

    fn store(&self, field: &NSTextField) {
        let tag = field.tag() as usize;
        if let Some(row) = self
            .ivars()
            .chart
            .borrow_mut()
            .rows
            .get_mut(tag / PART_STRIDE)
            .and_then(|rows| rows.get_mut(tag % PART_STRIDE))
        {
            row.change = field.stringValue().to_string();
        }
    }

    fn arguments(&self) -> Result<Vec<String>, String> {
        self.ivars()
            .chart
            .borrow()
            .arguments(&self.ivars().tempo.stringValue().to_string())
    }
}

pub fn edit(mtm: MainThreadMarker, path: &Path) -> Result<Option<Vec<String>>, &'static str> {
    let chart = Corrections::read(path).ok_or("无法读取编配。请选择工坊导出的编配 JSON。")?;
    let editor = Editor::new(mtm, chart);
    let dialog = NSAlert::new(mtm);
    dialog.setMessageText(ns_string!("校正编配"));
    let title = format!(
        "{} / {}",
        path.parent().map(name).unwrap_or_default(),
        name(path)
    );
    dialog.setInformativeText(&NSString::from_str(&title));
    dialog.setAccessoryView(Some(&editor.ivars().page));
    dialog.addButtonWithTitle(ns_string!("选择导出目录…"));
    dialog.addButtonWithTitle(ns_string!("取消"));
    while dialog.runModal() == NSAlertFirstButtonReturn {
        dialog.window().makeFirstResponder(None);
        match editor.arguments() {
            Ok(args) => return Ok(Some(args)),
            Err(problem) => dialog.setInformativeText(&NSString::from_str(&problem)),
        }
    }
    Ok(None)
}

pub fn smoke_test(parent: &NSView) {
    let chart = Corrections::parse(
        br#"{"bpm":120,"beats":[{"t":0,"chord":"C"},
        {"t":0.5,"chord":"C"}],"melody":[{"t":1,"midi":62}]}"#,
    )
    .unwrap();
    let editor = Editor::new(parent.mtm(), chart);
    let views = editor.ivars();
    parent.addSubview(&views.page);
    views.tempo.setStringValue(ns_string!("96"));
    for (part, value) in ["G7", "66"].iter().enumerate() {
        views.part.setSelectedSegment(part as isize);
        editor.refresh();
        let cell = views
            .table
            .viewAtColumn_row_makeIfNecessary(3, 0, true)
            .unwrap()
            .downcast::<NSTextField>()
            .unwrap();
        cell.setStringValue(&NSString::from_str(value));
        // SAFETY: The notification object is the field being edited.
        let notification = unsafe {
            NSNotification::notificationWithName_object(
                NSControlTextDidChangeNotification,
                Some(&cell),
            )
        };
        editor.controlTextDidChange(&notification);
    }
    crate::smoke::draw(&views.page, "editor");
    views.page.removeFromSuperview();
    assert_eq!(
        editor.arguments().unwrap(),
        ["--tempo", "96", "--chord", "1=G7", "--note", "1=66"]
    );
}
