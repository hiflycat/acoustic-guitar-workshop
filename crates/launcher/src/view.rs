use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadOnly, sel};
use objc2_app_kit::*;
use objc2_foundation::{MainThreadMarker, NSIndexSet, NSPoint, NSRange, NSString, ns_string};

use crate::controls::*;
use crate::workflow::{Batch, Capabilities, Export, KEYS, Settings, State, name};

pub struct View {
    pub window: Retained<NSWindow>,
    pub tasks: Tasks,
    resources: Retained<NSTextField>,
    edit: Retained<NSButton>,
    drop: Retained<Landing>,
    heading: Retained<NSTextField>,
    hint: Retained<NSTextField>,
    choose: Retained<NSButton>,
    full: Retained<NSButton>,
    stop: Retained<NSButton>,
    meter: Retained<NSProgressIndicator>,
    length: Retained<NSPopUpButton>,
    offset: Retained<NSTextField>,
    tempo: Retained<NSTextField>,
    style: Retained<NSSegmentedControl>,
    hands: Retained<NSSegmentedControl>,
    key: Retained<NSPopUpButton>,
    scope: Retained<NSPopUpButton>,
    score: Retained<NSSegmentedControl>,
    lyrics: Retained<NSButton>,
    lossless: Retained<NSButton>,
    quick: Retained<NSButton>,
    device: Retained<NSPopUpButton>,
    report: Retained<NSTextField>,
    details: Retained<NSTextField>,
    folder: Retained<NSButton>,
    play: Retained<NSButton>,
    read: Retained<NSButton>,
}

impl View {
    pub fn new(mtm: MainThreadMarker, owner: &AnyObject) -> Self {
        // SAFETY: The delegate retains both windows; neither releases itself on close.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0.0, 0.0, 570.0, 688.0),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::FullSizeContentView,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setTitle(ns_string!("木吉他工坊"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        window.setMovableByWindowBackground(true);
        window.setBackgroundColor(Some(&color(CANVAS)));
        window.center();
        let page = window.contentView().unwrap();
        let secondary = |x, y, w, h, title: &str, selector| {
            action(&page, rect(x, y, w, h), title, false, owner, selector)
        };
        label(
            &page,
            "木吉他工坊",
            rect(31.0, 624.0, 220.0, 38.0),
            26.0,
            INK,
        );
        let resources = label(
            &page,
            "正在检查本机音色与分轨配置…",
            rect(32.0, 594.0, 510.0, 22.0),
            12.0,
            QUIET,
        );
        let edit = secondary(327.0, 623.0, 108.0, 36.0, "校正编配…", sel!(editChart:));
        secondary(443.0, 623.0, 99.0, 36.0, "任务列表", sel!(showJobs:));

        let drop = Landing::new(&page, rect(28.0, 383.0, 514.0, 201.0));
        let heading = label(&drop, "", rect(18.0, 94.0, 478.0, 31.0), 20.0, INK);
        let hint = label(&drop, "", rect(18.0, 69.0, 478.0, 20.0), 13.0, QUIET);
        heading.setAlignment(NSTextAlignment::Center);
        hint.setAlignment(NSTextAlignment::Center);
        let choose = action(
            &drop,
            rect(185.0, 17.0, 144.0, 39.0),
            "选择音频…",
            true,
            owner,
            sel!(selectFiles:),
        );
        let full = action(
            &drop,
            rect(267.0, 17.0, 130.0, 39.0),
            "导出整首…",
            false,
            owner,
            sel!(exportFull:),
        );
        let stop = action(
            &drop,
            rect(204.0, 14.0, 106.0, 36.0),
            "停止转换",
            false,
            owner,
            sel!(stopBatch:),
        );
        let meter = NSProgressIndicator::initWithFrame(
            NSProgressIndicator::alloc(mtm),
            rect(54.0, 62.0, 406.0, 10.0),
        );
        meter.setIndeterminate(false);
        meter.setMinValue(0.0);
        meter.setMaxValue(100.0);
        drop.addSubview(&meter);

        for (title, y) in [
            ("转换范围", 338.0),
            ("编配方式", 295.0),
            ("触弦声", 247.0),
            ("目标调", 197.0),
            ("谱式", 151.0),
        ] {
            label(&page, title, rect(31.0, y, 86.0, 23.0), 14.0, INK);
        }
        let length = popup(
            &page,
            rect(135.0, 331.0, 137.0, 36.0),
            "转换范围",
            &["整首", "试听 15 秒", "试听 30 秒"],
        );
        label(
            &page,
            "起点（秒）",
            rect(284.0, 338.0, 70.0, 23.0),
            13.0,
            INK,
        );
        let offset = field(&page, rect(348.0, 334.0, 64.0, 29.0), "试听起点（秒）", "0");
        label(&page, "BPM", rect(427.0, 338.0, 36.0, 23.0), 13.0, INK);
        let tempo = field(
            &page,
            rect(466.0, 334.0, 74.0, 29.0),
            "原录音速度 BPM",
            "自动",
        );
        tempo.setToolTip(Some(ns_string!(
            "原录音节拍提示 45 至 200。已有编配请用「校正编配」调速。"
        )));
        let style = segments(
            &page,
            rect(135.0, 288.0, 407.0, 36.0),
            "编配方式",
            &["指弹与扫弦", "纯指弹", "加强扫弦"],
        );
        let hands = segments(
            &page,
            rect(135.0, 240.0, 407.0, 36.0),
            "触弦声",
            &["轻一些", "自然", "更明显"],
        );
        hands.setSelectedSegment(1);
        hands.setToolTip(Some(ns_string!("调整击勾弦触点、松弦和换把摩擦声。")));
        let key = popup(&page, rect(135.0, 189.0, 115.0, 37.0), "目标调", &["原调"]);
        for k in &KEYS[1..] {
            key.addItemWithTitle(&NSString::from_str(&format!("{k} 调")));
        }
        key.setToolTip(Some(ns_string!(
            "同步移调旋律、和弦和六线谱。原调保留输入音频或编配的当前调。"
        )));
        label(&page, "导出", rect(278.0, 197.0, 43.0, 23.0), 14.0, INK);
        let scope = popup(
            &page,
            rect(326.0, 189.0, 216.0, 37.0),
            "导出内容",
            &["音频和吉他谱 PDF", "仅吉他谱 PDF", "仅音频"],
        );
        scope.setToolTip(Some(ns_string!(
            "选好文件后会弹出导出目录选择框。每种模式都会保留编配文件。"
        )));
        let score = segments(
            &page,
            rect(135.0, 144.0, 407.0, 36.0),
            "吉他谱样式",
            &["弹唱谱（含简谱）", "旋律六线谱", "双吉他谱"],
        );
        score.setToolTip(Some(ns_string!("弹唱谱：和弦图、伴奏六线谱和旋律简谱。旋律六线谱：主旋律品位和技巧。双吉他谱：上下两行分别为旋律和伴奏。")));
        let device = popup(
            &page,
            rect(28.0, 99.0, 103.0, 34.0),
            "分轨设备",
            &["自动 GPU", "仅 CPU"],
        );
        device.setControlSize(NSControlSize::Regular);
        device.setToolTip(Some(ns_string!(
            "自动模式优先用 Apple GPU（MPS）分轨，不可用时使用 CPU。快速试编和重弹编配跳过分轨。"
        )));
        let lyrics = checkbox(&page, rect(139.0, 104.0, 125.0, 26.0), "自动加歌词", "");
        lyrics.setState(1);
        let lossless = checkbox(
            &page,
            rect(270.0, 104.0, 147.0, 26.0),
            "另存无损 FLAC",
            "将同一份音频另存为 24 位、48 kHz FLAC。",
        );
        let quick = checkbox(
            &page,
            rect(428.0, 104.0, 114.0, 26.0),
            "快速试编",
            "不分离人声和乐器，适合快速预览。正常转换请勿勾选。",
        );
        for control in [&*length as &NSControl, &scope, &key, &score, &quick] {
            target(control, owner, sel!(settingsChanged:));
        }
        let rule = NSBox::initWithFrame(NSBox::alloc(mtm), rect(31.0, 88.0, 508.0, 1.0));
        rule.setBoxType(NSBoxType::Separator);
        page.addSubview(&rule);
        let report = label(&page, "", rect(31.0, 48.0, 314.0, 24.0), 14.0, INK);
        let details = label(&page, "", rect(31.0, 25.0, 324.0, 21.0), 12.0, QUIET);
        let folder = secondary(437.0, 24.0, 105.0, 43.0, "查看成品", sel!(reveal:));
        let play = secondary(355.0, 24.0, 76.0, 43.0, "试听", sel!(listen:));
        let read = secondary(273.0, 24.0, 76.0, 43.0, "看谱", sel!(readScore:));
        read.setToolTip(Some(ns_string!("打开最后一首成功导出的吉他谱 PDF")));
        play.setToolTip(Some(ns_string!("打开最后一首成功导出的木吉他演奏 MP3")));
        let view = Self {
            window,
            tasks: Tasks::new(mtm, owner),
            resources,
            edit,
            drop,
            heading,
            hint,
            choose,
            full,
            stop,
            meter,
            length,
            offset,
            tempo,
            style,
            hands,
            key,
            scope,
            score,
            lyrics,
            lossless,
            quick,
            device,
            report,
            details,
            folder,
            play,
            read,
        };
        view.idle(&Batch::default());
        view.enable(false, false);
        view.describe();
        view
    }

    pub fn settings(&self) -> Settings {
        Settings {
            style: ["auto", "pick", "strum"][self.style.selectedSegment() as usize],
            hands: ["0.55", "1.0", "1.48"][self.hands.selectedSegment() as usize],
            key: KEYS[self.key.indexOfSelectedItem() as usize],
            cpu: self.device.indexOfSelectedItem() == 1,
            bpm: self.tempo.stringValue().to_string(),
            preview: [None, Some(15), Some(30)][self.length.indexOfSelectedItem() as usize],
            start: self.offset.stringValue().to_string(),
            lyrics: self.lyrics.state() == 1,
            export: [Export::Both, Export::Score, Export::Audio]
                [self.scope.indexOfSelectedItem() as usize],
            score: ["song", "lead", "duo"][self.score.selectedSegment() as usize],
            flac: self.lossless.state() == 1,
            quick: self.quick.state() == 1,
        }
    }

    pub fn checked(&self, caps: Option<Capabilities>) {
        if let Some(caps) = caps {
            text(&self.resources, &caps.summary());
            for index in [0, 2] {
                self.scope
                    .itemAtIndex(index)
                    .unwrap()
                    .setEnabled(caps.audio());
            }
            if !caps.audio() {
                self.scope.selectItemAtIndex(1);
            }
            if !caps.stems {
                self.quick.setState(1);
            }
            if !caps.mps {
                self.device
                    .itemAtIndex(0)
                    .unwrap()
                    .setTitle(ns_string!("自动 CPU"));
            }
        } else {
            text(
                &self.resources,
                "无法启动本地引擎，请检查工坊旁的转换.command 和运行环境。",
            );
        }
        self.describe();
    }

    pub fn enable(&self, ready: bool, stems: bool) {
        let score = self.scope.indexOfSelectedItem() != 2;
        let audio = self.scope.indexOfSelectedItem() != 1;
        self.choose.setEnabled(ready);
        self.edit.setEnabled(ready);
        self.length.setEnabled(ready);
        self.tempo.setEnabled(ready);
        self.offset
            .setEnabled(ready && self.length.indexOfSelectedItem() != 0);
        self.style.setEnabled(ready);
        self.hands.setEnabled(ready);
        self.key.setEnabled(ready);
        self.scope.setEnabled(ready);
        self.score.setEnabled(ready && score);
        self.lossless.setEnabled(ready && audio);
        if !audio {
            self.lossless.setState(0);
        }
        self.quick.setEnabled(ready && stems);
        self.device
            .setEnabled(ready && stems && self.quick.state() != 1);
        self.lyrics.setEnabled(ready);
        let (title, help) = if score {
            (
                "自动加歌词",
                "优先读取一起拖入的 LRC，也会查找同名 LRC 或编配里的歌词。没有歌词时仍然出谱。",
            )
        } else {
            (
                "保留已有歌词",
                "保留编配已有的歌词。仅导出音频时不会读取外部 LRC。",
            )
        };
        self.lyrics.setTitle(&NSString::from_str(title));
        self.lyrics.setToolTip(Some(&NSString::from_str(help)));
    }

    pub fn describe(&self) {
        let kind = self.score.selectedSegment() as usize;
        let name = ["弹唱谱", "旋律六线谱", "双吉他谱"][kind];
        let description = [
            "和弦图、伴奏六线谱和旋律简谱",
            "主旋律的弦号、品位、节奏和演奏技巧",
            "旋律和伴奏分别用两行六线谱表示",
        ][kind];
        match self.settings().export {
            Export::Both => self.status(&format!("木吉他音频 + {name}"), description),
            Export::Score => self.status(&format!("{name} PDF"), description),
            Export::Audio => self.status("木吉他音频", "一份 MP3  ·  320 kbps  ·  保留编配文件"),
        }
    }

    pub fn whole_song(&self) {
        self.length.selectItemAtIndex(0);
        self.offset.setEnabled(false);
    }

    pub fn pending_lyric(&self, filename: &str) {
        self.lyrics.setState(1);
        if self.scope.indexOfSelectedItem() == 2 {
            self.scope.selectItemAtIndex(0);
        }
        text(&self.heading, filename);
        text(&self.hint, "歌词已就绪，请放入对应的音频或编配.json");
    }

    pub fn status(&self, title: &str, detail: &str) {
        text(&self.report, title);
        text(&self.details, detail);
    }

    fn show_outputs(&self, pdf: bool, audio: bool) {
        self.play.setHidden(!audio);
        self.read.setHidden(!pdf);
        self.read
            .setFrameOrigin(NSPoint::new(if audio { 273.0 } else { 355.0 }, 24.0));
        let width = if pdf && audio { 234.0 } else { 314.0 };
        self.report.setFrame(rect(31.0, 48.0, width, 24.0));
        self.details.setFrame(rect(31.0, 25.0, width, 21.0));
    }

    pub fn idle(&self, batch: &Batch) {
        let full = batch.can_export_full();
        self.drop.set_disabled(false);
        self.choose.setHidden(false);
        self.choose
            .setFrameOrigin(NSPoint::new(if full { 111.0 } else { 185.0 }, 17.0));
        self.full.setHidden(!full);
        self.stop.setHidden(true);
        self.meter.setHidden(true);
        self.hint.setFrameOrigin(NSPoint::new(18.0, 69.0));
        if full {
            text(&self.heading, "片段已就绪");
            text(&self.hint, "可打开成品检查片段，或用原录音导出整首");
        } else {
            text(&self.heading, "拖入音频或编配文件");
            text(&self.hint, "自动匹配同名 LRC，也可以将歌词和音频一起拖入");
        }
        self.show_outputs(
            batch.latest.as_ref().is_some_and(|o| o.pdf),
            batch.latest.as_ref().is_some_and(|o| o.audio),
        );
    }

    pub fn running(&self, batch: &Batch, index: usize, destination: &std::path::Path) {
        self.enable(false, false);
        self.drop.set_disabled(true);
        self.choose.setHidden(true);
        self.full.setHidden(true);
        self.stop.setHidden(false);
        self.stop.setEnabled(true);
        self.meter.setHidden(false);
        self.meter.setDoubleValue(0.0);
        self.hint.setFrameOrigin(NSPoint::new(18.0, 76.0));
        text(&self.heading, &name(&batch.inputs.sources[index]));
        text(&self.hint, "正在准备本地引擎…");
        self.show_outputs(false, false);
        self.status(
            &format!("正在转换 {} / {}", index + 1, batch.jobs.len()),
            &format!("导出到：{}", name(destination)),
        );
        self.folder
            .setToolTip(Some(&NSString::from_str(&destination.to_string_lossy())));
    }

    pub fn queued(&self) {
        text(&self.details, "另有文件等待转换");
    }

    pub fn progress(&self, batch: &Batch, index: usize) {
        let job = &batch.jobs[index];
        if !batch.stopped && job.state != State::Failed {
            text(&self.heading, &name(&batch.inputs.sources[index]));
            text(
                &self.hint,
                &format!("{}   ·   {}%", job.message, job.percent),
            );
            text(
                &self.report,
                &format!("正在转换 {} / {}", index + 1, batch.jobs.len()),
            );
            self.meter.setDoubleValue(batch.progress(index));
        }
    }

    pub fn stopping(&self) {
        self.stop.setEnabled(false);
        text(&self.hint, "正在停止…");
    }

    pub fn smoke_select_preview(&self) {
        assert!(!self.offset.isEnabled());
        assert!(self.device.isEnabled());
        self.device.selectItemAtIndex(1);
        self.score.setSelectedSegment(2);
        self.length.selectItemAtIndex(1);
        // SAFETY: Invoke the setting control's actual action/target pair.
        unsafe {
            self.length
                .sendAction_to(self.length.action(), self.length.target().as_deref())
        };
        assert!(self.offset.isEnabled());
        self.offset.setStringValue(ns_string!("75"));
        assert!(self.settings().cpu);
        assert_eq!(self.settings().score, "duo");
        assert_eq!(self.settings().preview, Some(15));
    }

    pub fn smoke_check_outputs(&self) {
        assert!(!self.full.isHidden() && !self.read.isHidden() && !self.play.isHidden());
        assert!(self.stop.isHidden());
        assert!(self.tasks.retry.isEnabled());
    }
}

pub struct Tasks {
    pub panel: Retained<NSPanel>,
    pub table: Retained<NSTableView>,
    info: Retained<NSTextField>,
    retry: Retained<NSButton>,
    open: Retained<NSButton>,
}

impl Tasks {
    fn new(mtm: MainThreadMarker, owner: &AnyObject) -> Self {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            rect(0.0, 0.0, 610.0, 370.0),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: The delegate, not the close button, owns the panel.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setTitle(ns_string!("转换任务"));
        panel.setFloatingPanel(true);
        panel.setBackgroundColor(Some(&color(CANVAS)));
        panel.center();
        let page = panel.contentView().unwrap();
        let table = table(
            &page,
            rect(16.0, 87.0, 578.0, 267.0),
            &[("文件", 186.0), ("进度", 62.0), ("状态", 284.0)],
        );
        let info = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        info.setFrame(rect(20.0, 10.0, 354.0, 65.0));
        info.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        info.setTextColor(Some(&color(QUIET)));
        info.setMaximumNumberOfLines(4);
        page.addSubview(&info);
        let retry = action(
            &page,
            rect(380.0, 26.0, 105.0, 35.0),
            "重试所选",
            false,
            owner,
            sel!(retrySelection:),
        );
        let open = action(
            &page,
            rect(490.0, 26.0, 105.0, 35.0),
            "查看成品",
            false,
            owner,
            sel!(openSelection:),
        );
        Self {
            panel,
            table,
            info,
            retry,
            open,
        }
    }

    pub fn selected(&self) -> Option<usize> {
        usize::try_from(self.table.selectedRow()).ok()
    }

    pub fn selection(&self, batch: &Batch, available: bool) {
        let selected = self
            .selected()
            .and_then(|i| batch.jobs.get(i).map(|job| (i, job)));
        if let Some((i, job)) = selected {
            let mut detail = job.message.clone();
            if let Some(folder) = &job.folder {
                detail.push_str(&format!("\n{}", folder.display()));
            }
            text(&self.info, &detail);
            self.info.setToolTip(Some(&NSString::from_str(&format!(
                "{}\n{detail}",
                batch.inputs.sources[i].display()
            ))));
            self.open.setEnabled(job.folder.is_some());
            self.retry.setEnabled(available && job.state.retryable());
        } else {
            text(
                &self.info,
                if batch.jobs.is_empty() {
                    "导入文件后，这里会显示每首的进度。"
                } else {
                    "选择一首查看详情。"
                },
            );
            self.open.setEnabled(false);
            self.retry.setEnabled(false);
        }
    }

    pub fn reload(&self, batch: &Batch, index: Option<usize>, available: bool) {
        if let Some(index) = index {
            self.table.reloadDataForRowIndexes_columnIndexes(
                &NSIndexSet::indexSetWithIndex(index),
                &NSIndexSet::indexSetWithIndexesInRange(NSRange::new(0, 3)),
            );
        } else {
            self.table.reloadData();
        }
        self.selection(batch, available);
    }

    pub fn show(&self, batch: &Batch, available: bool) {
        self.reload(batch, None, available);
        if !batch.jobs.is_empty() && self.selected().is_none() {
            let index = batch
                .jobs
                .iter()
                .position(|job| job.state.retryable())
                .unwrap_or(0);
            self.table.selectRowIndexes_byExtendingSelection(
                &NSIndexSet::indexSetWithIndex(index),
                false,
            );
            self.table.scrollRowToVisible(index as isize);
        }
        self.panel.makeKeyAndOrderFront(None);
    }

    pub fn cell(&self, batch: &Batch, column: usize, row: usize) -> Option<Retained<NSView>> {
        let job = batch.jobs.get(row)?;
        let source = &batch.inputs.sources[row];
        let value = match column {
            0 => name(source),
            1 => format!("{}%", job.percent),
            2 => job.message.clone(),
            _ => return None,
        };
        let field = NSTextField::labelWithString(&NSString::from_str(&value), self.table.mtm());
        field.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        let help = if column == 0 {
            source.to_string_lossy()
        } else {
            job.message.as_str().into()
        };
        field.setToolTip(Some(&NSString::from_str(&help)));
        if job.state == State::Failed {
            field.setTextColor(Some(&NSColor::systemRedColor()));
        }
        Some(field.into_super().into_super())
    }
}
