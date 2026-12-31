import AppKit
import UniformTypeIdentifiers

private func color(_ hex: Int) -> NSColor {
    NSColor(srgbRed: CGFloat((hex >> 16) & 255) / 255,
            green: CGFloat((hex >> 8) & 255) / 255,
            blue: CGFloat(hex & 255) / 255, alpha: 1)
}
private let ink = color(0x203D34), quiet = color(0x68736B), leaf = color(0x225947)
private let canvas = color(0xF7F5EF), paper = color(0xFFFEFA)

@discardableResult
func label(_ parent: NSView, _ title: String, _ box: NSRect, _ size: CGFloat,
           _ tint: NSColor, _ weight: NSFont.Weight = .regular,
           _ alignment: NSTextAlignment = .left) -> NSTextField {
    let view = NSTextField(labelWithString: title)
    view.frame = box; view.textColor = tint; view.font = .systemFont(ofSize:size, weight:weight)
    view.lineBreakMode = .byTruncatingMiddle; view.alignment = alignment
    view.maximumNumberOfLines = 1
    parent.addSubview(view); return view
}

class Action: NSButton {
    var solid = true
    init(_ title: String, frame: NSRect, target: AnyObject, action: Selector, solid: Bool = true) {
        super.init(frame:frame)
        self.title = title; self.target = target; self.action = action; self.solid = solid
        isBordered = false; setButtonType(.momentaryPushIn); focusRingType = .none
        setAccessibilityLabel(title)
    }
    required init?(coder: NSCoder) { fatalError() }
    override func draw(_ rect: NSRect) {
        let button = NSBezierPath(roundedRect:bounds.insetBy(dx:1,dy:1), xRadius:10,yRadius:10)
        (solid ? (isHighlighted ? ink : leaf) : (isHighlighted ? color(0xE2E9DF) : paper)).setFill(); button.fill()
        if !solid { color(0xCCD5C9).setStroke();button.lineWidth = 1;button.stroke() }
        let style:[NSAttributedString.Key:Any] = [.font:NSFont.systemFont(ofSize:solid ? 14 : 13, weight:.semibold),
            .foregroundColor:solid ? NSColor.white : (isEnabled ? leaf : quiet.withAlphaComponent(0.5))]
        let text = title as NSString; let size = text.size(withAttributes:style)
        text.draw(at:NSPoint(x:(bounds.width-size.width)/2,y:(bounds.height-size.height)/2),withAttributes:style)
        if window?.firstResponder === self { NSColor.keyboardFocusIndicatorColor.setStroke();button.lineWidth=2;button.stroke() }
    }
    override func resetCursorRects() { addCursorRect(bounds, cursor:.pointingHand) }
}

// A small inlaid sound hole and six continuous strings, drawn at display resolution.
class Rosette: NSView {
    override func draw(_ rect: NSRect) {
        let cx=bounds.midX, cy=bounds.midY, r:CGFloat=29
        func circle(_ radius:CGFloat,_ c:NSColor) {
            c.setFill(); NSBezierPath(ovalIn:NSRect(x:cx-radius,y:cy-radius,width:radius*2,height:radius*2)).fill()
        }
        for (a,c) in [(r,0xB7753E),(r-1,0xFFEFCE),(r-4,0xCC8B4C),(r-7,0xF1D5A7),(r-9,0x2D4F42)] {
            circle(a,color(c))
        }
        for i in 0..<6 {
            let y=cy-11.25+CGFloat(i)*4.5
            let path=NSBezierPath(); path.move(to:NSPoint(x:cx-64,y:y));path.line(to:NSPoint(x:cx+64,y:y))
            path.lineWidth=1.3-CGFloat(i)*0.12; color(0xD9A36B).setStroke();path.stroke()
        }
    }
    override func hitTest(_ p:NSPoint) -> NSView? { nil }
}

class Landing: NSView {
    var border = false { didSet { needsDisplay = true } }
    var enabled = true
    var receive: (([URL])->Void)?
    var choose: (()->Void)?
    var types:Set<String> = ["mp3","wav","aif","aiff","flac","m4a","aac","ogg","opus","json","lrc"]
    override init(frame:NSRect) { super.init(frame:frame); registerForDraggedTypes([.fileURL]) }
    required init?(coder:NSCoder){fatalError()}
    override func draw(_ rect:NSRect) {
        let path = NSBezierPath(roundedRect:bounds.insetBy(dx:1,dy:1),xRadius:20,yRadius:20)
        (border ? color(0xE9F3EA):paper).setFill();path.fill()
        (border ? leaf : color(0xC9CEC0)).setStroke();path.lineWidth=border ? 2 : 1.2
        path.setLineDash([6,4],count:2,phase:0);path.stroke()
    }
    func files(_ session:NSDraggingInfo) -> [URL] {
        let list=session.draggingPasteboard.readObjects(forClasses:[NSURL.self],options:[.urlReadingFileURLsOnly:true]) as? [URL] ?? []
        return list.filter{$0.isFileURL}
    }
    override func draggingEntered(_ session:NSDraggingInfo) -> NSDragOperation {
        border = enabled && files(session).contains{ types.contains($0.pathExtension.lowercased()) }
        return border ? .copy : []
    }
    override func draggingExited(_ session:NSDraggingInfo?) { border=false }
    override func performDragOperation(_ session:NSDraggingInfo) -> Bool {
        border=false;let list=files(session); guard enabled && !list.isEmpty else{return false}
        receive?(list);return true
    }
    override func mouseDown(with event:NSEvent){if enabled{choose?()}}
}

private func tableBox(_ parent:NSView, _ table:NSTableView, _ frame:NSRect, _ columns:[(String,CGFloat)]) {
    let scroll=NSScrollView(frame:frame)
    scroll.borderType = .bezelBorder
    scroll.hasVerticalScroller=true
    table.usesAlternatingRowBackgroundColors=true
    table.rowHeight=29
    table.style = .plain
    for (i, spec) in columns.enumerated() {
        let col=NSTableColumn(identifier:NSUserInterfaceItemIdentifier(String(i)))
        col.title=spec.0;col.width=spec.1;col.resizingMask=[]
        table.addTableColumn(col)
    }
    scroll.documentView=table
    parent.addSubview(scroll)
}

private struct Job {
    enum State { case waiting, active, done, failed, stopped }
    let source:URL
    var state:State = .waiting
    var progress=0
    var message="等待转换"
    var folder:URL?
}

private final class JobList: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    let panel=NSPanel(contentRect:NSRect(x:0,y:0,width:610,height:370),
                      styleMask:[.titled,.closable],backing:.buffered,defer:false)
    let table=NSTableView()
    private let retry=NSButton()
    private let open=NSButton()
    private let info=NSTextField(wrappingLabelWithString:"")
    var retryItem:((Int)->Void)?
    var jobs=[Job]()
    var busy=false
    override init(){
        super.init()
        panel.title="转换任务";panel.isReleasedWhenClosed=false;panel.isFloatingPanel=true
        let page=panel.contentView!
        tableBox(page,table,NSRect(x:16,y:87,width:578,height:267),
                 [("文件",189),("进度",64),("状态",292)])
        table.delegate=self;table.dataSource=self
        info.frame=NSRect(x:20,y:10,width:354,height:65)
        info.font = .systemFont(ofSize:12);info.textColor=quiet
        info.maximumNumberOfLines=4;page.addSubview(info)
        for (button,x,title,action) in [(retry,380,"重试所选",#selector(retrySelection)),
                                        (open,490,"查看成品",#selector(openSelection))] {
            button.frame=NSRect(x:x,y:26,width:105,height:32)
            button.bezelStyle = .rounded;button.title=title;button.target=self;button.action=action
            page.addSubview(button)
        }
        panel.center()
    }
    func numberOfRows(in tableView:NSTableView)->Int {jobs.count}
    func tableView(_ tableView:NSTableView,viewFor column:NSTableColumn?,row:Int)->NSView? {
        let job=jobs[row]
        let text=[job.source.lastPathComponent,"\(job.progress)%",job.message][Int(column!.identifier.rawValue)!]
        let cell=NSTextField(labelWithString:text)
        cell.lineBreakMode = .byTruncatingMiddle
        cell.toolTip=column==table.tableColumns.first ? job.source.path : job.message
        if job.state == .failed {cell.textColor = .systemRed}
        return cell
    }
    func tableViewSelectionDidChange(_ notification:Notification){selection()}
    private func selection(){
        let i=table.selectedRow
        guard jobs.indices.contains(i) else {
            info.stringValue=jobs.isEmpty ? "导入文件后，这里会显示每首的进度。" : "选择一首查看详情。"
            open.isEnabled=false;retry.isEnabled=false;return
        }
        let job=jobs[i]
        info.stringValue=job.message;info.toolTip=job.source.path+"\n"+job.message
        open.isEnabled=job.folder != nil
        retry.isEnabled = !busy && (job.state == .failed || job.state == .stopped)
    }
    func refresh(_ index:Int?=nil){
        if let i=index, table.numberOfRows==jobs.count {
            table.reloadData(forRowIndexes:IndexSet(integer:i),columnIndexes:IndexSet(integersIn:0..<3))
        } else { table.reloadData() }
        selection()
    }
    func show(){
        refresh()
        if !jobs.isEmpty && table.selectedRow < 0 {
            table.selectRowIndexes(IndexSet(integer:jobs.firstIndex{$0.state == .failed} ?? 0),
                                   byExtendingSelection:false)
        }
        panel.makeKeyAndOrderFront(nil)
    }
    @objc private func openSelection(){
        let i=table.selectedRow
        if jobs.indices.contains(i),let url=jobs[i].folder {NSWorkspace.shared.open(url)}
    }
    @objc private func retrySelection(){
        if retry.isEnabled {retryItem?(table.selectedRow)}
    }
}

private final class ChartEditor: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSTextFieldDelegate {
    private let table=NSTableView()
    private let mode=NSSegmentedControl(labels:["逐拍和弦","旋律音高"],trackingMode:.selectOne,target:nil,action:nil)
    private let tempo=NSTextField()
    private let help=NSTextField(labelWithString:"")
    private let rows:[[[String:Any]]]
    private let originalTempo:Double
    private var changes=[[Int:String](),[Int:String]()]
    let view=NSView(frame:NSRect(x:0,y:0,width:442,height:365))

    init?(_ url:URL){
        guard let size=try? url.resourceValues(forKeys:[.fileSizeKey]).fileSize,size<=9_000_000,
              let data=try? Data(contentsOf:url),
              let chart=try? JSONSerialization.jsonObject(with:data) as? [String:Any],
              let beats=chart["beats"] as? [[String:Any]],(2..<7000).contains(beats.count),
              let notes=chart["melody"] as? [[String:Any]],notes.count<=16000,
              let speed=chart["bpm"] as? Double,speed.isFinite,
              beats.allSatisfy({$0["chord"] is String && $0["t"] is Double}),
              notes.allSatisfy({$0["midi"] is Int && $0["t"] is Double}) else {return nil}
        rows=[beats,notes];originalTempo=speed
        super.init()
        mode.frame=NSRect(x:0,y:327,width:216,height:32)
        mode.selectedSegment=0;mode.target=self;mode.action=#selector(switchPart)
        mode.setEnabled(!notes.isEmpty,forSegment:1);view.addSubview(mode)
        label(view,"速度 BPM",NSRect(x:251,y:331,width:80,height:22),13,ink)
        tempo.frame=NSRect(x:339,y:330,width:99,height:25)
        tempo.stringValue=String(speed);tempo.setAccessibilityLabel("编配速度 BPM")
        view.addSubview(tempo)
        help.frame=NSRect(x:0,y:294,width:442,height:22);help.textColor=quiet
        help.font = .systemFont(ofSize:12);view.addSubview(help)
        tableBox(view,table,NSRect(x:0,y:30,width:442,height:258),
                 [("序号",62),("起点（秒）",112),("原值",111),("修改为",122)])
        table.dataSource=self;table.delegate=self
        label(view,"调速会同步移动节拍、旋律和歌词。导出副本，保留原文件。",
              NSRect(x:0,y:1,width:442,height:20),12,quiet)
        switchPart()
    }
    @objc private func switchPart(){
        let part=mode.selectedSegment
        help.stringValue=part==0
            ? "输入和弦，如 C、F#m、Bb、G7、Am7。用 - 表示休止。"
            : "输入 MIDI 音高 40 至 78。加 1 升高半音，减 1 降低半音。"
        table.reloadData();table.scrollRowToVisible(0)
    }
    func numberOfRows(in tableView:NSTableView)->Int {rows[mode.selectedSegment].count}
    func tableView(_ tableView:NSTableView,viewFor column:NSTableColumn?,row:Int)->NSView? {
        let part=mode.selectedSegment, item=rows[part][row]
        let original=part==0 ? item["chord"] as! String : String(item["midi"] as! Int)
        switch column?.identifier.rawValue {
        case "0":return NSTextField(labelWithString:String(row+1))
        case "1":return NSTextField(labelWithString:String(format:"%.3f",item["t"] as! Double))
        case "2":return NSTextField(labelWithString:original)
        default:
            let field=NSTextField(string:changes[part][row] ?? "")
            field.placeholderString=original;field.tag=part*20000+row;field.delegate=self
            field.setAccessibilityLabel("第 \(row+1) \(part==0 ? "拍和弦" : "个旋律音高")")
            return field
        }
    }
    func controlTextDidChange(_ obj:Notification){
        guard let field=obj.object as? NSTextField else{return}
        let value=field.stringValue.trimmingCharacters(in:.whitespacesAndNewlines)
        changes[field.tag/20000][field.tag%20000]=value.isEmpty ? nil : value
    }
    func arguments() throws -> [String] {
        func error(_ text:String)->NSError {
            NSError(domain:"GuitarWorkshop",code:1,userInfo:[NSLocalizedDescriptionKey:text])
        }
        guard let value=Double(tempo.stringValue),(20...320).contains(value) else {
            throw error("请输入 20 至 320 之间的速度。")
        }
        var args=value==originalTempo ? [] : ["--tempo",String(value)]
        for part in 0...1 {
            for i in changes[part].keys.sorted() {
                let edit=changes[part][i]!
                if part==0 {
                    let pattern="^(?:[A-Ga-g]|[ACDFGacdfg]#|[ABDEGabdeg]b)m?7?$"
                    if edit != "-" && edit.range(of:pattern,options:.regularExpression)==nil {
                        throw error("第 \(i+1) 拍和弦不适用于此编配。")
                    }
                } else if !(40...78).contains(Int(edit) ?? -1) {
                    throw error("第 \(i+1) 个音的 MIDI 音高超出范围。")
                }
                args += [part==0 ? "--chord" : "--note","\(i+1)=\(edit)"]
            }
        }
        return args
    }
    #if VERIFY
    func exerciseEdits(){
        tempo.stringValue="96"
        for (part,index,value) in [(0,0,"G"),(1,1,"66")] {
            mode.selectedSegment=part;switchPart()
            let field=table.view(atColumn:3,row:index,makeIfNecessary:true) as! NSTextField
            field.stringValue=value
            controlTextDidChange(Notification(name:NSControl.textDidChangeNotification,object:field))
        }
    }
    #endif
}

class Workshop: NSObject, NSApplicationDelegate {
    private var window:NSWindow!
    private let base = Bundle.main.bundleURL.deletingLastPathComponent()
    private let drop = Landing(frame:NSRect(x:28,y:383,width:514,height:201))
    private let meter=NSProgressIndicator(frame:NSRect(x:54,y:62,width:406,height:10))
    private let tempo=NSTextField()
    private let length=NSPopUpButton(frame:.zero,pullsDown:false)
    private let offset=NSTextField()
    private var resources:NSTextField!, editButton:Action!, fullButton:Action!
    private let tasks=JobList()
    private var batchFiles=[URL]()
    private var batchEdits=[String]()
    private var retryIndex:Int?
    private var checking=true
    private var hasStems=false
    private var canExportFull=false
    private let style=NSSegmentedControl(labels:["指弹与扫弦","纯指弹","加强扫弦"],trackingMode:.selectOne,target:nil,action:nil)
    private let fingers=NSSegmentedControl(labels:["轻一些","自然","更明显"],trackingMode:.selectOne,target:nil,action:nil)
    private let keyMenu=NSPopUpButton(frame:.zero,pullsDown:false)
    private let keys=["auto","G","E","D","C","A","F","B","Bb","Eb","Ab","Db","F#"]
    private let scope=NSPopUpButton(frame:.zero,pullsDown:false)
    private let scoreType=NSSegmentedControl(labels:["弹唱谱（含简谱）","旋律六线谱","双吉他谱"],trackingMode:.selectOne,target:nil,action:nil)
    private let includeLyrics=NSButton(checkboxWithTitle:"自动加歌词",target:nil,action:nil)
    private var pendingLyrics:URL?
    private var madePDF=false, madeAudio=false
    private var scoreButton:Action!
    private let lossless=NSButton(checkboxWithTitle:"另存无损 FLAC",target:nil,action:nil)
    private let quick=NSButton(checkboxWithTitle:"快速试编",target:nil,action:nil)
    private var heading:NSTextField!, hint:NSTextField!, report:NSTextField!, details:NSTextField!
    private var chooseButton:Action!, cancelButton:Action!, folderButton:Action!, playButton:Action!
    private var process:Process?
    private var waiting=[URL]()
    private var output:URL?
    private var errors=[String]()
    private var summary="", latest=""
    private var success=0, total=0
    private var stopped=false
    private var testing=false
    private var choosing=false
    private lazy var destination=base.appendingPathComponent("成品",isDirectory:true)

    private func menu() {
        let bar=NSMenu(),root=NSMenuItem();bar.addItem(root)
        let items=NSMenu();root.submenu=items
        items.addItem(withTitle:"选择音频…",action:#selector(selectFiles),keyEquivalent:"o").target=self
        items.addItem(withTitle:"查看成品",action:#selector(reveal),keyEquivalent:"r").target=self
        items.addItem(withTitle:"使用说明",action:#selector(guide),keyEquivalent:"?").target=self
        items.addItem(.separator())
        items.addItem(withTitle:"隐藏木吉他工坊",action:#selector(NSApplication.hide(_:)),keyEquivalent:"h")
        items.addItem(withTitle:"退出木吉他工坊",action:#selector(NSApplication.terminate(_:)),keyEquivalent:"q")
        NSApp.mainMenu=bar
    }
    func applicationDidFinishLaunching(_ notification:Notification) {
        NSApp.appearance=NSAppearance(named:.aqua);menu()
        window=NSWindow(contentRect:NSRect(x:0,y:0,width:570,height:688),styleMask:[.titled,.closable,.miniaturizable,.fullSizeContentView], backing:.buffered,defer:false)
        window.isReleasedWhenClosed=false;window.title="木吉他工坊";window.titleVisibility = .hidden
        window.titlebarAppearsTransparent=true;window.backgroundColor=canvas;window.isMovableByWindowBackground=true
        window.center();let page=window.contentView!
        label(page,"木吉他工坊",NSRect(x:31,y:624,width:220,height:38),26,ink,.bold)
        resources=label(page,"正在检查本机音色与分轨配置…",NSRect(x:32,y:594,width:510,height:22),12,quiet)
        editButton=Action("校正编配…",frame:NSRect(x:327,y:623,width:108,height:36),target:self,action:#selector(editChart),solid:false)
        editButton.isEnabled=false
        page.addSubview(editButton)
        page.addSubview(Action("任务列表",frame:NSRect(x:443,y:623,width:99,height:36),target:self,action:#selector(showJobs),solid:false))
        tasks.retryItem={ [weak self] index in self?.retry(index) }
        page.addSubview(drop);drop.addSubview(Rosette(frame:NSRect(x:171,y:124,width:172,height:64)))
        heading=label(drop,"拖入音频或编配文件",NSRect(x:18,y:94,width:478,height:31),20,ink,.semibold,.center)
        hint=label(drop,"自动匹配同名 LRC，也可以将歌词和音频一起拖入",NSRect(x:18,y:69,width:478,height:20),13,quiet,.regular,.center)
        chooseButton=Action("选择音频…",frame:NSRect(x:185,y:17,width:144,height:39),target:self,action:#selector(selectFiles))
        drop.addSubview(chooseButton);drop.choose={ [weak self] in self?.selectFiles() }
        drop.receive={ [weak self] urls in self?.start(urls) }
        fullButton=Action("导出整首…",frame:NSRect(x:267,y:17,width:130,height:39),target:self,action:#selector(exportFull),solid:false)
        drop.addSubview(fullButton);fullButton.isHidden=true
        cancelButton=Action("停止转换",frame:NSRect(x:204,y:14,width:106,height:36),target:self,action:#selector(stop),solid:false)
        drop.addSubview(cancelButton);cancelButton.isHidden=true
        meter.isIndeterminate=false;meter.minValue=0;meter.maxValue=100;meter.isHidden=true;drop.addSubview(meter)
        label(page,"转换范围",NSRect(x:31,y:338,width:86,height:23),14,ink,.semibold)
        length.frame=NSRect(x:135,y:331,width:137,height:36)
        length.controlSize = .large;length.addItems(withTitles:["整首","试听 15 秒","试听 30 秒"])
        length.target=self;length.action=#selector(settingsChanged)
        length.setAccessibilityLabel("转换范围");page.addSubview(length)
        label(page,"起点（秒）",NSRect(x:284,y:338,width:70,height:23),13,ink)
        offset.frame=NSRect(x:348,y:334,width:64,height:29);offset.placeholderString="0"
        offset.controlSize = .large;offset.isEnabled=false;offset.setAccessibilityLabel("试听起点（秒）")
        page.addSubview(offset)
        label(page,"BPM",NSRect(x:427,y:338,width:36,height:23),13,ink)
        tempo.frame=NSRect(x:466,y:334,width:74,height:29);tempo.controlSize = .large
        tempo.placeholderString="自动";tempo.setAccessibilityLabel("原录音速度 BPM")
        tempo.toolTip="原录音节拍提示 45 至 200。已有编配请用「校正编配」调速。";page.addSubview(tempo)
        label(page,"编配方式",NSRect(x:31,y:295,width:86,height:23),14,ink,.semibold)
        style.frame=NSRect(x:135,y:288,width:407,height:36);style.selectedSegment=0;style.controlSize = .large
        style.segmentDistribution = .fillEqually;page.addSubview(style)
        label(page,"触弦声",NSRect(x:31,y:247,width:86,height:23),14,ink,.semibold)
        fingers.frame=NSRect(x:135,y:240,width:407,height:36);fingers.selectedSegment=1;fingers.controlSize = .large
        fingers.segmentDistribution = .fillEqually;fingers.toolTip="调整击勾弦触点、松弦和换把摩擦声。";page.addSubview(fingers)
        label(page,"目标调",NSRect(x:31,y:197,width:86,height:23),14,ink,.semibold)
        keyMenu.controlSize = .large
        keyMenu.addItems(withTitles:["原调"] + keys.dropFirst().map{$0 + " 调"})
        keyMenu.frame=NSRect(x:135,y:189,width:115,height:37)
        keyMenu.target=self;keyMenu.action=#selector(settingsChanged)
        keyMenu.toolTip="同步移调旋律、和弦和六线谱，音色不做变速处理。原调保留输入音频或编配的当前调。"
        keyMenu.setAccessibilityLabel("目标调");page.addSubview(keyMenu)
        label(page,"导出",NSRect(x:278,y:197,width:43,height:23),14,ink,.semibold)
        scope.controlSize = .large
        scope.addItems(withTitles:["音频和吉他谱 PDF","仅吉他谱 PDF","仅音频"])
        scope.frame=NSRect(x:326,y:189,width:216,height:37)
        scope.target=self;scope.action=#selector(settingsChanged)
        scope.setAccessibilityLabel("导出内容")
        scope.toolTip="选好文件后会弹出导出目录选择框。每种模式都会保留编配文件。"
        page.addSubview(scope)
        label(page,"谱式",NSRect(x:31,y:151,width:86,height:23),14,ink,.semibold)
        scoreType.frame=NSRect(x:135,y:144,width:407,height:36);scoreType.selectedSegment=0;scoreType.controlSize = .large
        scoreType.segmentDistribution = .fillEqually;scoreType.target=self;scoreType.action=#selector(settingsChanged)
        scoreType.setAccessibilityLabel("吉他谱样式")
        scoreType.toolTip="弹唱谱：和弦图、伴奏六线谱和旋律简谱。旋律六线谱：主旋律品位和技巧。双吉他谱：上下两行分别为旋律和伴奏。"
        page.addSubview(scoreType)
        includeLyrics.state = .on;includeLyrics.frame=NSRect(x:139,y:104,width:125,height:26)
        includeLyrics.toolTip="优先读取和音频一起拖入的 LRC，也会查找同目录的同名 LRC 或编配里的歌词。没有歌词时仍然出谱。"
        page.addSubview(includeLyrics)
        lossless.frame=NSRect(x:270,y:104,width:147,height:26);lossless.toolTip="将同一份音频另存为 24 位、48 kHz FLAC。"
        quick.frame=NSRect(x:428,y:104,width:114,height:26);quick.toolTip="不分离人声和乐器，适合快速预览。正常转换请勿勾选。"
        page.addSubview(lossless);page.addSubview(quick)
        let rule=NSBox(frame:NSRect(x:31,y:88,width:508,height:1));rule.boxType = .separator;page.addSubview(rule)
        report=label(page,"木吉他音频 + 吉他谱",NSRect(x:31,y:48,width:314,height:24),14,ink,.semibold)
        details=label(page,"和弦图、伴奏六线谱和旋律简谱",NSRect(x:31,y:25,width:324,height:21),12,quiet)
        folderButton=Action("查看成品",frame:NSRect(x:437,y:24,width:105,height:43),target:self,action:#selector(reveal),solid:false)
        playButton=Action("试听",frame:NSRect(x:355,y:24,width:76,height:43),target:self,action:#selector(listen),solid:false)
        scoreButton=Action("看谱",frame:NSRect(x:273,y:24,width:76,height:43),target:self,action:#selector(readScore),solid:false)
        scoreButton.toolTip="打开最后一首的吉他谱 PDF"
        page.addSubview(scoreButton);scoreButton.isHidden=true
        page.addSubview(folderButton);page.addSubview(playButton);playButton.isHidden=true
        #if VERIFY
        testing=true
        if ProcessInfo.processInfo.environment["TEST_MINIMAL"]=="1" {
            checked(["ffmpeg":true,"ffprobe":true,"samples":false,"stems":false])
            return
        }
        #else
        window.makeKeyAndOrderFront(nil);NSApp.activate(ignoringOtherApps:true)
        #endif
        checkResources()
    }
    private func checked(_ report:[String:Bool]?){
        checking=false
        applyResources(report)
        #if VERIFY
        capture("start")
        if ProcessInfo.processInfo.environment["TEST_QUICK"]=="1" {quick.state = .on}
        if let value=ProcessInfo.processInfo.environment["TEST_PREVIEW"] {
            length.selectItem(at:value=="15" ? 1 : 2)
            offset.stringValue=ProcessInfo.processInfo.environment["TEST_START"] ?? "0"
        }
        if let key=ProcessInfo.processInfo.environment["TEST_KEY"],let index=keys.firstIndex(of:key){keyMenu.selectItem(at:index)}
        if let mode=ProcessInfo.processInfo.environment["TEST_SCOPE"],let index=Int(mode){scope.selectItem(at:index)}
        if let id=ProcessInfo.processInfo.environment["TEST_SCORE"],let index=Int(id){scoreType.selectedSegment=index}
        if ProcessInfo.processInfo.environment["TEST_PICK"]=="1"{style.selectedSegment=1}
        settingsChanged();capture("selected")
        let args=CommandLine.arguments.dropFirst().map{URL(fileURLWithPath:$0)}
        if args.isEmpty{NSApp.terminate(nil);return}
        if ProcessInfo.processInfo.environment["TEST_EDIT"]=="1" {
            let editor=ChartEditor(args[0])!
            editor.exerciseEdits()
            let edits=try! editor.arguments()
            precondition(edits==["--tempo","96.0","--chord","1=G","--note","2=66"])
            start(args,corrections:edits);return
        }
        waiting=args
        #endif
        drainQueue()
    }
    private func checkResources(){
        let launcher=base.appendingPathComponent("转换.command")
        DispatchQueue.global(qos:.userInitiated).async { [weak self] in
            let check=Process(),pipe=Pipe()
            check.executableURL=launcher;check.arguments=["--check"]
            check.standardOutput=pipe;check.standardError=FileHandle.nullDevice
            var report:[String:Bool]?
            do {
                try check.run()
                let bytes=pipe.fileHandleForReading.readDataToEndOfFile()
                check.waitUntilExit()
                report=try JSONSerialization.jsonObject(with:bytes) as? [String:Bool]
            } catch {report=nil}
            let result=report
            DispatchQueue.main.async { self?.checked(result) }
        }
    }
    private func applyResources(_ report:[String:Bool]?){
        editButton.isEnabled=true
        guard let report=report else {
            resources.stringValue="无法启动本地引擎，请按使用说明检查 Python 环境。";return
        }
        let decoder=report["ffmpeg"]==true
        let audio=decoder && report["samples"]==true && report["ffprobe"]==true
        hasStems=report["stems"]==true
        scope.autoenablesItems=false
        scope.item(at:0)?.isEnabled=audio
        scope.item(at:2)?.isEnabled=audio
        if !audio {scope.selectItem(at:1)}
        if !hasStems {quick.state = .on}
        quick.isEnabled=hasStems
        if !decoder {
            resources.stringValue="未找到 FFmpeg。可用已有编配导出吉他谱。"
        } else {
            let bank=audio ? "音频导出可用" : (report["samples"]==true ? "缺少 ffprobe，仅出谱" : "缺少音色库，仅出谱")
            resources.stringValue="本地处理，音频不上传。  \(bank) · \(hasStems ? "可分轨" : "无分轨模型，使用快速试编")"
        }
        resources.toolTip=resources.stringValue
        settingsChanged()
    }
    @objc private func showJobs(){tasks.show()}
    @objc private func exportFull(){
        guard process==nil,!choosing,!batchFiles.isEmpty else{return}
        length.selectItem(at:0);settingsChanged()
        start(batchFiles)
    }
    @objc private func editChart(){
        guard process==nil,!choosing else{return}
        let picker=NSOpenPanel()
        picker.allowedContentTypes=[.json];picker.prompt="校正编配"
        picker.directoryURL=output ?? destination
        picker.message="选择编配 JSON。校正后另存到新的歌曲文件夹。"
        choosing=true
        picker.beginSheetModal(for:window){ [weak self] answer in
            DispatchQueue.main.async {
                guard let self=self else{return}
                self.choosing=false
                guard answer == .OK,let url=picker.url else{self.drainQueue();return}
                self.correct(url)
            }
        }
    }
    private func correct(_ url:URL){
        guard let editor=ChartEditor(url) else {
            alert("无法读取编配。请选择工坊导出的编配 JSON。");drainQueue();return
        }
        let dialog=NSAlert()
        dialog.messageText="校正编配"
        dialog.informativeText=url.deletingLastPathComponent().lastPathComponent+" / "+url.lastPathComponent
        dialog.accessoryView=editor.view
        dialog.addButton(withTitle:"选择导出目录…");dialog.addButton(withTitle:"取消")
        choosing=true
        while dialog.runModal() == .alertFirstButtonReturn {
            do {
                let args=try editor.arguments()
                choosing=false;length.selectItem(at:0);settingsChanged()
                start([url],corrections:args);return
            } catch {dialog.informativeText=error.localizedDescription}
        }
        choosing=false;drainQueue()
    }
    private func retry(_ index:Int){
        guard process==nil,!choosing,tasks.jobs.indices.contains(index) else{return}
        picked(destination,for:batchFiles,corrections:batchEdits,retry:index)
    }
    func application(_ sender:NSApplication,open urls:[URL]) {
        if window==nil { waiting+=urls;return }
        window.makeKeyAndOrderFront(nil);start(urls)
    }
    @objc func selectFiles() {
        guard process==nil, !choosing else{return}
        choosing=true
        let panel=NSOpenPanel();panel.allowsMultipleSelection=true;panel.canChooseDirectories=false
        panel.allowedContentTypes=drop.types.compactMap{UTType(filenameExtension:$0)}
        panel.prompt="下一步";panel.message="选择音频或编配.json，可同时选 LRC 歌词。下一步选择导出目录。"
        panel.beginSheetModal(for:window) { [weak self] result in
            let chosen = result == .OK ? panel.urls : []
            DispatchQueue.main.async {
                guard let self=self else{return}
                self.choosing=false
                if chosen.isEmpty { self.drainQueue() } else { self.start(chosen) }
            }
        }
    }
    @objc func settingsChanged(){
        let withScore = process==nil && scope.indexOfSelectedItem != 2
        includeLyrics.isEnabled=process==nil;scoreType.isEnabled=withScore
        includeLyrics.title=scope.indexOfSelectedItem==2 ? "保留已有歌词" : "自动加歌词"
        includeLyrics.toolTip=scope.indexOfSelectedItem==2
            ? "保留编配已有的歌词。仅导出音频时不会读取外部 LRC。"
            : "优先读取一起拖入的 LRC，也会查找同名 LRC 或编配里的歌词。没有歌词时仍然出谱。"
        offset.isEnabled=process==nil && length.indexOfSelectedItem != 0
        lossless.isEnabled = process==nil && scope.indexOfSelectedItem != 1
        if scope.indexOfSelectedItem == 1 {lossless.state = .off}
        guard process==nil, output==nil else{return}
        let mode=scope.indexOfSelectedItem
        let kind=scoreType.selectedSegment
        let name=["弹唱谱","旋律六线谱","双吉他谱"][kind]
        let desc=["和弦图、伴奏六线谱和旋律简谱","主旋律的弦号、品位、节奏和演奏技巧","旋律和伴奏分别用两行六线谱表示"][kind]
        report.stringValue=["木吉他音频 + "+name,name+" PDF","木吉他音频"][mode]
        details.stringValue=mode==2 ? "一份 MP3  ·  320 kbps  ·  保留编配文件" : desc
    }
    @objc func readScore(){
        guard let url=output else{return}
        let files=(try? FileManager.default.contentsOfDirectory(at:url,includingPropertiesForKeys:nil)) ?? []
        if let score=files.first(where:{$0.lastPathComponent.hasSuffix("-吉他谱.pdf")}){NSWorkspace.shared.open(score)}
    }
    @objc func guide(){NSWorkspace.shared.open(base.appendingPathComponent("使用说明.md"))}
    @objc func reveal(){
        let url = total==1 ? (output ?? destination) : destination
        NSWorkspace.shared.open(url)
    }
    @objc func listen(){
        guard let url=output else{return}
        let files=(try? FileManager.default.contentsOfDirectory(at:url,includingPropertiesForKeys:nil)) ?? []
        if let track=files.first(where:{$0.lastPathComponent.hasSuffix("-木吉他演奏.mp3")}){NSWorkspace.shared.open(track)}
    }
    @objc func stop() {
        guard let p=process, p.isRunning else{return}
        stopped=true;cancelButton.isEnabled=false;hint.stringValue="正在停止…";p.terminate()
    }
    func busy(_ isBusy:Bool) {
        chooseButton.isHidden=isBusy;cancelButton.isHidden = !isBusy;meter.isHidden = !isBusy
        fullButton.isHidden=isBusy || !canExportFull
        chooseButton.frame.origin.x=canExportFull ? 111 : 185
        editButton.isEnabled = !isBusy
        length.isEnabled = !isBusy;tempo.isEnabled = !isBusy
        offset.isEnabled = !isBusy && length.indexOfSelectedItem != 0
        tasks.busy=isBusy;tasks.refresh()
        cancelButton.isEnabled=true;drop.enabled = !isBusy
        fingers.isEnabled = !isBusy;style.isEnabled = !isBusy;quick.isEnabled = !isBusy && hasStems
        keyMenu.isEnabled = !isBusy;scope.isEnabled = !isBusy
        scoreType.isEnabled = !isBusy && scope.indexOfSelectedItem != 2
        includeLyrics.isEnabled = !isBusy
        lossless.isEnabled = !isBusy && scope.indexOfSelectedItem != 1
        hint.frame.origin.y=isBusy ? 76:69
    }
    private func drainQueue(){
        guard process==nil, !choosing, !checking, !waiting.isEmpty else {return}
        let files=waiting
        waiting.removeAll()
        start(files)
    }

    // All entry points, including Finder and reloaded JSON, go through this
    // sheet. Nothing is rendered or written until the user confirms a folder.
    private func start(_ urls:[URL],corrections:[String]=[]) {
        guard !urls.isEmpty else {return}
        if process != nil || choosing || checking {
            waiting+=urls
            if process != nil {details.stringValue="另有文件等待转换"}
            return
        }
        let sources=urls.filter{$0.pathExtension.lowercased() != "lrc"}
        var lyrics=urls.filter{$0.pathExtension.lowercased() == "lrc"}
        if sources.isEmpty {
            guard lyrics.count==1 else {alert("批量加词时，请把同名歌词和对应的音频一起拖入。");return}
            pendingLyrics=lyrics[0];includeLyrics.state = .on
            if scope.indexOfSelectedItem==2 {scope.selectItem(at:0);settingsChanged()}
            heading.stringValue=lyrics[0].lastPathComponent
            hint.stringValue="歌词已就绪，请放入对应的音频或编配.json"
            return
        }
        if lyrics.isEmpty, let selected=pendingLyrics,corrections.isEmpty {lyrics.append(selected)}
        if length.indexOfSelectedItem != 0 && sources.contains(where:{$0.pathExtension.lowercased()=="json"}) {
            alert("片段试听需要原录音。重弹已有编配时请选择「整首」。");drainQueue();return
        }
        let items=sources+lyrics
        choosing=true
        let panel=NSOpenPanel()
        panel.title="选择导出目录"
        panel.prompt="导出到这里"
        panel.canChooseFiles=false
        panel.canChooseDirectories=true
        panel.canCreateDirectories=true
        panel.allowsMultipleSelection=false
        panel.directoryURL=destination
        panel.message=sources.count == 1 ? "选择导出目录。工坊会在这里创建以曲名命名的文件夹。" : "为这 \(sources.count) 首选择导出目录。每首会保存到单独的文件夹。"
        #if VERIFY
        precondition(!panel.canChooseFiles && panel.canChooseDirectories && panel.canCreateDirectories && !panel.allowsMultipleSelection)
        let env=ProcessInfo.processInfo.environment
        if env["TEST_CANCEL"]=="1" {
            picked(nil,for:items)
            precondition(process==nil && !choosing && output==nil)
            print("verified: cancelled before launch");NSApp.terminate(nil);return
        }
        let path=env["TEST_FOLDER"] ?? env["ST"]!+"/score/gui"
        picked(URL(fileURLWithPath:path,isDirectory:true),for:items,corrections:corrections)
        #else
        panel.beginSheetModal(for:window) { [weak self] result in
            let folder = result == .OK ? panel.url : nil
            DispatchQueue.main.async { self?.picked(folder,for:items,corrections:corrections) }
        }
        #endif
    }

    private func picked(_ folder:URL?, for urls:[URL],corrections:[String]=[],retry:Int?=nil) {
        choosing=false
        guard let folder=folder else {
            if pendingLyrics != nil {
                pendingLyrics=nil;heading.stringValue="拖入音频或编配文件"
                hint.stringValue="自动匹配同名 LRC，也可以将歌词和音频一起拖入"
            }
            drainQueue();return
        }
        guard FileManager.default.isWritableFile(atPath:folder.path) else {
            alert("无法写入此目录，请选择其他导出目录。")
            drainQueue();return
        }
        let p=Process(),stream=Pipe()
        p.executableURL=base.appendingPathComponent("转换.command")
        var args=["--gui","--style",["auto","pick","strum"][style.selectedSegment]]
        args += ["--hands",["0.55","1.0","1.48"][fingers.selectedSegment]]
        args += ["--key",keys[keyMenu.indexOfSelectedItem]]
        let sources=urls.filter{$0.pathExtension.lowercased() != "lrc"}
        let active=retry.map{[sources[$0]]} ?? sources
        let raw=active.contains{$0.pathExtension.lowercased() != "json"}
        if raw && !tempo.stringValue.isEmpty {
            guard let bpm=Double(tempo.stringValue),(45...200).contains(bpm) else {
                alert("原录音速度请留空或填写 45 至 200 之间的 BPM。");drainQueue();return
            }
            args += ["--bpm",String(bpm)]
        }
        if length.indexOfSelectedItem != 0 && raw {
            guard let value=Double(offset.stringValue.isEmpty ? "0" : offset.stringValue),
                  value>=0,value<900 else {alert("起点需要在 0 至 900 秒以内。");drainQueue();return}
            args += ["--preview",length.indexOfSelectedItem==1 ? "15" : "30","--start",String(value)]
        }
        if let i=retry {args += ["--only-index",String(i+1)]}
        args += corrections
        if includeLyrics.state != .on {args.append("--no-lyrics")}
        if scope.indexOfSelectedItem != 2 {
            args += ["--score",["song","lead","duo"][scoreType.selectedSegment]]
        }
        if scope.indexOfSelectedItem == 0 {args.append("--tab")}
        if scope.indexOfSelectedItem == 1 {args.append("--tab-only")}
        if lossless.state == .on && scope.indexOfSelectedItem != 1 {args.append("--flac")}
        if quick.state == .on {args.append("--quick")}
        args += ["-o",folder.path]
        p.arguments=args+["--"]+urls.map{$0.path};p.standardOutput=stream
        p.standardError=FileHandle.standardError
        p.standardInput=FileHandle.nullDevice;p.currentDirectoryURL=base
        do { try p.run() } catch {
            alert("无法打开转换引擎。请保留工坊文件夹和运行环境。\n\(error.localizedDescription)")
            drainQueue();return
        }
        destination=folder;pendingLyrics=nil
        retryIndex=retry
        if let i=retry {
            tasks.jobs[i]=Job(source:sources[i])
        } else {
            batchFiles=urls;batchEdits=corrections
            tasks.jobs=sources.map{Job(source:$0)}
            output=nil;latest="";summary="";madePDF=false;madeAudio=false
        }
        canExportFull=args.contains("--preview")
        stopped=false;total=sources.count;success=tasks.jobs.filter{$0.state == .done}.count;errors=[]
        scoreButton.isHidden=true
        report.frame.size.width=314;details.frame.size.width=324
        process=p;busy(true);playButton.isHidden=true;meter.doubleValue=0
        report.stringValue="正在转换 \((retry ?? 0)+1) / \(total)"
        details.stringValue="导出到："+destination.lastPathComponent
        folderButton.toolTip=destination.path
        heading.stringValue=sources[retry ?? 0].lastPathComponent;hint.stringValue="正在准备本地引擎…"
        if total>1 && !testing { tasks.show() }
        DispatchQueue.global(qos:.userInitiated).async { [weak self] in
            let reader=stream.fileHandleForReading;var buffer=Data()
            while true {
                let data=reader.availableData
                if data.isEmpty {break}
                buffer.append(data)
                while let end=buffer.firstIndex(of:10) {
                    let line=Data(buffer[..<end]);buffer.removeSubrange(...end)
                    if let msg=try? JSONSerialization.jsonObject(with:line) as? [String:Any] {
                        DispatchQueue.main.async { [weak self] in self?.update(msg) }
                    }
                }
            }
            p.waitUntilExit()
            DispatchQueue.main.async { [weak self] in self?.finish(p.terminationStatus) }
        }
    }
    private func update(_ msg:[String:Any]) {
        let n=msg["current"] as? Int ?? 1, percent=msg["percent"] as? Int ?? 0
        guard tasks.jobs.indices.contains(n-1),!stopped || msg["folder"] != nil else{return}
        let text=msg["text"] as? String ?? ""
        tasks.jobs[n-1].progress=percent;tasks.jobs[n-1].message=text
        tasks.jobs[n-1].state = .active
        defer {tasks.refresh(n-1)}
        if msg["error"] as? Bool == true {
            tasks.jobs[n-1].state = .failed;errors.append(text);return
        }
        heading.stringValue=msg["name"] as? String ?? "";hint.stringValue="\(text)   ·   \(percent)%"
        report.stringValue="正在转换 \(n) / \(total)"
        meter.doubleValue=retryIndex==nil ? Double((n-1)*100+percent)/Double(total) : Double(percent)
        if let path=msg["folder"] as? String {
            madePDF=msg["tab"] as? Bool ?? false;madeAudio=msg["audio"] as? Bool ?? true
            output=URL(fileURLWithPath:path);success+=1;summary=text;latest=msg["song"] as? String ?? ""
            tasks.jobs[n-1].state = .done;tasks.jobs[n-1].folder=output
        }
        #if VERIFY
        if percent==50{capture("working")}
        #endif
    }
    func finish(_ status:Int32) {
        for i in tasks.jobs.indices where retryIndex == nil || retryIndex == i {
            if tasks.jobs[i].state == .active || tasks.jobs[i].state == .waiting {
                tasks.jobs[i].state = stopped ? .stopped : .failed
                tasks.jobs[i].message=stopped ? "已停止，可单独重试" : "转换未完成，请检查本地环境。"
            }
        }
        canExportFull=canExportFull && success>0
        busy(false);process=nil;playButton.isHidden = !madeAudio
        scoreButton.isHidden = !madePDF
        scoreButton.frame.origin.x=madeAudio ? 273 : 355
        report.frame.size.width=madePDF && madeAudio ? 234 : 314
        details.frame.size.width=madePDF && madeAudio ? 234 : 314
        heading.stringValue=canExportFull ? "片段已就绪" : "拖入音频或编配文件"
        hint.stringValue=canExportFull ? "可打开成品检查片段，或用原录音导出整首" : "自动匹配同名 LRC，也可以将歌词和音频一起拖入"
        if stopped {waiting=[];report.stringValue="转换已停止";details.stringValue="已完成的文件会保留。"}
        else if status==0 && (success==total || retryIndex != nil && errors.isEmpty) {
            report.stringValue=success==1 ? "完成 · "+latest : "已完成 \(success) 首"
            details.stringValue=success==1 ? summary : "可在任务列表中查看每首成品。"
            if success != total {report.stringValue="已完成 \(success) / \(total) 首"}
        } else {
            report.stringValue="完成 \(success) / \(total) 首";details.stringValue="部分文件未能转换，请检查音频。"
            alert(errors.isEmpty ? "引擎未能运行。请检查本机项目目录及运行环境。" : errors.prefix(5).joined(separator:"\n"))
        }
        details.toolTip=success==1 ? summary : details.stringValue
        #if VERIFY
        if let url=output { precondition(url.deletingLastPathComponent().standardizedFileURL.path==destination.standardizedFileURL.path) }
        if ProcessInfo.processInfo.environment["TEST_FULL"]=="1" && canExportFull {
            capture("excerpt");exportFull();return
        }
        if ProcessInfo.processInfo.environment["TEST_RETRY"]=="1" && retryIndex==nil {
            precondition(tasks.jobs.count==2 && tasks.jobs[0].state == .done && tasks.jobs[1].state == .failed)
            scoreType.selectedSegment=0
            retry(1);return
        }
        capture("done");print("verified: \(success) / \(total)");NSApp.terminate(nil)
        #endif
        drainQueue()
    }
    func alert(_ problem:String){
        if testing {print(problem);return}
        let a=NSAlert();a.messageText="转换未完成";a.informativeText=problem;a.addButton(withTitle:"知道了");a.runModal()
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ app:NSApplication)->Bool{true}
    func applicationWillTerminate(_ notification:Notification){if let p=process,p.isRunning{p.terminate()}}
    #if VERIFY
    private func capture(_ name:String) {
        let v=window.contentView!;v.layoutSubtreeIfNeeded();v.displayIfNeeded()
        let bitmap=v.bitmapImageRepForCachingDisplay(in:v.bounds)!
        v.cacheDisplay(in:v.bounds,to:bitmap)
        try! bitmap.representation(using:.png,properties:[:])!.write(to:URL(fileURLWithPath:ProcessInfo.processInfo.environment["ST"]!+"/score/"+name+".png"))
    }
    #endif
}
let app=NSApplication.shared, delegate=Workshop()
app.setActivationPolicy(.regular);app.delegate=delegate;app.run()
