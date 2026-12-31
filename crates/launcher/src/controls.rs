//! Native AppKit controls, shared typography, and the painted drop target.
use std::cell::Cell;
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSDictionary, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL,
};

use crate::workflow::{EXTENSIONS, has_extension};

pub const INK: u32 = 0x203D34;
pub const QUIET: u32 = 0x68736B;
const LEAF: u32 = 0x225947;
pub const CANVAS: u32 = 0xF7F5EF;
const PAPER: u32 = 0xFFFEFA;

pub fn color(rgb: u32) -> Retained<NSColor> {
    let channel = |shift| f64::from((rgb >> shift) & 255u32) / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(channel(16), channel(8), channel(0), 1.0)
}

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn text(field: &NSTextField, value: &str) {
    field.setStringValue(&NSString::from_str(value));
    field.setToolTip(Some(&NSString::from_str(value)));
}

pub fn label(
    parent: &NSView,
    title: &str,
    frame: NSRect,
    size: f64,
    tint: u32,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(title), parent.mtm());
    field.setFrame(frame);
    field.setTextColor(Some(&color(tint)));
    // AppKit chooses the Chinese system face for the requested weight.
    let weight = unsafe {
        if size >= 24.0 {
            NSFontWeightBold
        } else if size >= 14.0 {
            NSFontWeightSemibold
        } else {
            NSFontWeightRegular
        }
    };
    field.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    field.setMaximumNumberOfLines(1);
    parent.addSubview(&field);
    field
}

pub fn field(
    parent: &NSView,
    frame: NSRect,
    title: &str,
    placeholder: &str,
) -> Retained<NSTextField> {
    let edit = NSTextField::initWithFrame(NSTextField::alloc(parent.mtm()), frame);
    edit.setControlSize(NSControlSize::Large);
    edit.setPlaceholderString(Some(&NSString::from_str(placeholder)));
    edit.setAccessibilityLabel(Some(&NSString::from_str(title)));
    parent.addSubview(&edit);
    edit
}

// All targets are the main-thread app delegate or the editor, retained
// throughout the lifetime of their controls. Actions take a single sender.
pub fn target(control: &NSControl, owner: &AnyObject, action: Sel) {
    unsafe {
        control.setTarget(Some(owner));
        control.setAction(Some(action));
    }
}

pub fn segments(
    parent: &NSView,
    frame: NSRect,
    title: &str,
    items: &[&str],
) -> Retained<NSSegmentedControl> {
    let bar = NSSegmentedControl::initWithFrame(NSSegmentedControl::alloc(parent.mtm()), frame);
    bar.setSegmentCount(items.len() as isize);
    bar.setTrackingMode(NSSegmentSwitchTracking::SelectOne);
    bar.setSegmentDistribution(NSSegmentDistribution::FillEqually);
    bar.setControlSize(NSControlSize::Large);
    for (index, item) in items.iter().enumerate() {
        bar.setLabel_forSegment(&NSString::from_str(item), index as isize);
    }
    bar.setSelectedSegment(0);
    bar.setAccessibilityLabel(Some(&NSString::from_str(title)));
    parent.addSubview(&bar);
    bar
}

pub fn popup(
    parent: &NSView,
    frame: NSRect,
    title: &str,
    items: &[&str],
) -> Retained<NSPopUpButton> {
    let menu =
        NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(parent.mtm()), frame, false);
    menu.setControlSize(NSControlSize::Large);
    menu.setAutoenablesItems(false);
    for item in items {
        menu.addItemWithTitle(&NSString::from_str(item));
    }
    menu.setAccessibilityLabel(Some(&NSString::from_str(title)));
    parent.addSubview(&menu);
    menu
}

pub fn checkbox(parent: &NSView, frame: NSRect, title: &str, tooltip: &str) -> Retained<NSButton> {
    // SAFETY: No target or action is attached by this initializer.
    let button = unsafe {
        NSButton::checkboxWithTitle_target_action(
            &NSString::from_str(title),
            None,
            None,
            parent.mtm(),
        )
    };
    button.setFrame(frame);
    button.setToolTip(Some(&NSString::from_str(tooltip)));
    parent.addSubview(&button);
    button
}

pub fn table(parent: &NSView, frame: NSRect, columns: &[(&str, f64)]) -> Retained<NSTableView> {
    let mtm = parent.mtm();
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setBorderType(NSBorderType::BezelBorder);
    scroll.setHasVerticalScroller(true);
    let table = NSTableView::new(mtm);
    table.setUsesAlternatingRowBackgroundColors(true);
    table.setRowHeight(29.0);
    table.setStyle(NSTableViewStyle::Plain);
    // AppKit's default column padding varies by OS version. Leave room for
    // the last editable cell even with "Always show scroll bars" enabled.
    table.setIntercellSpacing(NSSize::new(8.0, 3.0));
    for (index, &(title, width)) in columns.iter().enumerate() {
        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(mtm),
            &NSString::from_str(&index.to_string()),
        );
        column.setTitle(&NSString::from_str(title));
        column.setWidth(width);
        column.setResizingMask(NSTableColumnResizingOptions::empty());
        table.addTableColumn(&column);
    }
    scroll.setDocumentView(Some(&table));
    parent.addSubview(&scroll);
    table
}

pub fn column_index(column: Option<&NSTableColumn>) -> Option<usize> {
    column?.identifier().to_string().parse().ok()
}

fn rounded(bounds: NSRect, radius: f64) -> Retained<NSBezierPath> {
    let shape = rect(1.0, 1.0, bounds.size.width - 2.0, bounds.size.height - 2.0);
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(shape, radius, radius)
}

define_class!(
    // SAFETY: Subclassing NSButton on the main thread; only drawing and
    // cursor feedback are customized. AppKit still handles input and focus.
    #[unsafe(super(NSButton, NSControl, NSView, NSResponder, NSObject))]
    #[name = "GWAction"]
    #[ivars = bool]
    struct Action;

    impl Action {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let bounds = self.bounds();
            let path = rounded(bounds, 10.0);
            let solid = *self.ivars();
            let background = match (solid, self.isHighlighted()) {
                (true, false) => LEAF,
                (true, true) => INK,
                (false, false) => PAPER,
                (false, true) => 0xE2E9DF,
            };
            color(background).setFill();
            path.fill();
            if !solid {
                color(0xCCD5C9).setStroke();
                path.stroke();
            }
            let foreground = if solid { NSColor::whiteColor() } else { color(LEAF) };
            let foreground = if self.isEnabled() { foreground }
                else { foreground.colorWithAlphaComponent(0.5) };
            let title = self.title();
            // SAFETY: Attributes match their AppKit keys; drawRect supplies
            // a current graphics context in the button's coordinate system.
            unsafe {
                let font = NSFont::systemFontOfSize_weight(if solid { 14.0 } else { 13.0 }, NSFontWeightSemibold);
                let attributes = NSDictionary::<NSString, AnyObject>::from_slices(
                    &[NSFontAttributeName, NSForegroundColorAttributeName], &[&font, &foreground]);
                let size = title.sizeWithAttributes(Some(&attributes));
                let origin = NSPoint::new((bounds.size.width - size.width) / 2.0, (bounds.size.height - size.height) / 2.0);
                title.drawAtPoint_withAttributes(origin, Some(&attributes));
            }
            let responder: &NSResponder = self;
            if let Some(current) = self.window().and_then(|w| w.firstResponder())
                && std::ptr::eq(&*current, responder) {
                NSColor::keyboardFocusIndicatorColor().setStroke();
                path.setLineWidth(2.0);
                path.stroke();
            }
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursors(&self) {
            self.addCursorRect_cursor(self.bounds(), &NSCursor::pointingHandCursor());
        }
    }
);

pub fn action(
    parent: &NSView,
    frame: NSRect,
    title: &str,
    solid: bool,
    owner: &AnyObject,
    selector: Sel,
) -> Retained<NSButton> {
    let this = Action::alloc(parent.mtm()).set_ivars(solid);
    // SAFETY: NSButton's designated initializer takes an NSRect.
    let button: Retained<Action> = unsafe { msg_send![super(this), initWithFrame: frame] };
    let title = NSString::from_str(title);
    button.setTitle(&title);
    button.setAccessibilityLabel(Some(&title));
    button.setBordered(false);
    button.setButtonType(NSButtonType::MomentaryPushIn);
    button.setFocusRingType(NSFocusRingType::None);
    target(&button, owner, selector);
    parent.addSubview(&button);
    button.into_super()
}

fn rosette(center: NSPoint) {
    let (x, y) = (center.x, center.y);
    for (r, tint) in [
        (29.0, 0xB7753E),
        (28.0, 0xFFEFCE),
        (25.0, 0xCC8B4C),
        (22.0, 0xF1D5A7),
        (20.0, 0x2D4F42),
    ] {
        color(tint).setFill();
        NSBezierPath::bezierPathWithOvalInRect(rect(x - r, y - r, 2.0 * r, 2.0 * r)).fill();
    }
    color(0xD9A36B).setStroke();
    for i in 0..6 {
        let line = NSBezierPath::bezierPath();
        let y = y - 11.25 + 4.5 * f64::from(i);
        line.moveToPoint(NSPoint::new(x - 64.0, y));
        line.lineToPoint(NSPoint::new(x + 64.0, y));
        line.setLineWidth(1.3 - 0.12 * f64::from(i));
        line.stroke();
    }
}

fn dragged_files(sender: &ProtocolObject<dyn NSDraggingInfo>) -> Vec<PathBuf> {
    let Some(items) = sender.draggingPasteboard().pasteboardItems() else {
        return vec![];
    };
    items
        .iter()
        .filter_map(|item| {
            // SAFETY: NSPasteboardTypeFileURL is an immutable system constant.
            let string = item.stringForType(unsafe { NSPasteboardTypeFileURL })?;
            let url = NSURL::URLWithString(&string)?;
            if !url.isFileURL() {
                return None;
            }
            url.to_file_path()
                .filter(|path| EXTENSIONS.iter().any(|ext| has_extension(path, ext)))
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct DropState {
    highlight: Cell<bool>,
    disabled: Cell<bool>,
}

define_class!(
    // SAFETY: NSView subclass with main-thread-only AppKit callbacks.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[name = "GWLanding"]
    #[ivars = DropState]
    pub(crate) struct Landing;

    unsafe impl NSObjectProtocol for Landing {}
    unsafe impl NSDraggingDestination for Landing {
        #[unsafe(method(draggingEntered:))]
        fn entered(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            let accept = !self.ivars().disabled.get() && !dragged_files(sender).is_empty();
            self.highlight(accept);
            if accept { NSDragOperation::Copy } else { NSDragOperation::empty() }
        }

        #[unsafe(method(draggingExited:))]
        fn exited(&self, _: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            self.highlight(false);
        }

        #[unsafe(method(performDragOperation:))]
        fn perform(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            self.highlight(false);
            let paths = dragged_files(sender);
            if self.ivars().disabled.get() || paths.is_empty() {
                false
            } else {
                crate::on_main(move |app| app.receive(paths));
                true
            }
        }
    }

    impl Landing {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let bounds = self.bounds();
            let path = rounded(bounds, 20.0);
            let active = self.ivars().highlight.get();
            color(if active { 0xE9F3EA } else { PAPER }).setFill();
            path.fill();
            color(if active { LEAF } else { 0xC9CEC0 }).setStroke();
            path.setLineWidth(if active { 2.0 } else { 1.2 });
            let dash = [6.0, 4.0];
            // SAFETY: The array is valid for the entire call.
            unsafe { path.setLineDash_count_phase(dash.as_ptr(), dash.len() as isize, 0.0) };
            path.stroke();
            rosette(NSPoint::new(bounds.size.width / 2.0, bounds.size.height - 45.0));
        }

        #[unsafe(method(mouseDown:))]
        fn click(&self, _: &NSEvent) {
            if !self.ivars().disabled.get() {
                crate::on_main(|app| app.select_files());
            }
        }
    }
);

impl Landing {
    pub fn new(parent: &NSView, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(parent.mtm()).set_ivars(DropState::default());
        // SAFETY: NSView's designated initializer, followed by registration
        // for the system's public file URL pasteboard type.
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
        parent.addSubview(&view);
        view
    }

    fn highlight(&self, active: bool) {
        self.ivars().highlight.set(active);
        self.setNeedsDisplay(true);
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.ivars().disabled.set(disabled);
        self.highlight(false);
    }
}
