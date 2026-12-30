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
            .foregroundColor:solid ? NSColor.white : leaf]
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

class Workshop: NSObject, NSApplicationDelegate {
    private var window:NSWindow!
    // Finder may move the launcher; prefer its siblings, then the original project.
    private let base:URL = {
        let sibling = Bundle.main.bundleURL.deletingLastPathComponent()
        if FileManager.default.isExecutableFile(atPath:sibling.appendingPathComponent("转换.command").path) { return sibling }
        if let stored = Bundle.main.object(forInfoDictionaryKey:"GuitarProject") as? String {
            return URL(fileURLWithPath:stored,isDirectory:true)
        }
        return sibling
    }()
    private let drop = Landing(frame:NSRect(x:28,y:345,width:514,height:217))
    private let meter=NSProgressIndicator(frame:NSRect(x:54,y:76,width:406,height:10))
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
        window=NSWindow(contentRect:NSRect(x:0,y:0,width:570,height:659),styleMask:[.titled,.closable,.miniaturizable,.fullSizeContentView], backing:.buffered,defer:false)
        window.isReleasedWhenClosed=false;window.title="木吉他工坊";window.titleVisibility = .hidden
        window.titlebarAppearsTransparent=true;window.backgroundColor=canvas;window.isMovableByWindowBackground=true
        window.center();let page=window.contentView!
        label(page,"木吉他工坊",NSRect(x:31,y:582,width:240,height:38),26,ink,.bold)
        label(page,"本地转换  /  音频不上传",NSRect(x:294,y:587,width:245,height:21),12,quiet,.medium,.right)
        page.addSubview(drop);drop.addSubview(Rosette(frame:NSRect(x:171,y:138,width:172,height:64)))
        heading=label(drop,"把 MP3 拖到这里",NSRect(x:18,y:102,width:478,height:32),21,ink,.semibold,.center)
        hint=label(drop,"自动匹配同名 LRC，也可以将歌词和音频一起拖入",NSRect(x:18,y:79,width:478,height:20),13,quiet,.regular,.center)
        chooseButton=Action("选择音频…",frame:NSRect(x:185,y:21,width:144,height:43),target:self,action:#selector(selectFiles))
        drop.addSubview(chooseButton);drop.choose={ [weak self] in self?.selectFiles() }
        drop.receive={ [weak self] urls in self?.start(urls) }
        cancelButton=Action("停止转换",frame:NSRect(x:204,y:16,width:106,height:37),target:self,action:#selector(stop),solid:false)
        drop.addSubview(cancelButton);cancelButton.isHidden=true
        meter.isIndeterminate=false;meter.minValue=0;meter.maxValue=100;meter.isHidden=true;drop.addSubview(meter)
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
        lossless.frame=NSRect(x:270,y:104,width:147,height:26);lossless.toolTip="演奏版额外导出 24 位、48 kHz FLAC。"
        quick.frame=NSRect(x:428,y:104,width:114,height:26);quick.toolTip="不分离人声和乐器，适合快速预览。正常转换请勿勾选。"
        page.addSubview(lossless);page.addSubview(quick)
        let rule=NSBox(frame:NSRect(x:31,y:88,width:508,height:1));rule.boxType = .separator;page.addSubview(rule)
        report=label(page,"演奏版 + 伴奏版 + 吉他谱",NSRect(x:31,y:48,width:314,height:24),14,ink,.semibold)
        details=label(page,"和弦图、伴奏六线谱和旋律简谱",NSRect(x:31,y:25,width:324,height:21),12,quiet)
        folderButton=Action("查看成品",frame:NSRect(x:437,y:24,width:105,height:43),target:self,action:#selector(reveal),solid:false)
        playButton=Action("试听",frame:NSRect(x:355,y:24,width:76,height:43),target:self,action:#selector(listen),solid:false)
        scoreButton=Action("看谱",frame:NSRect(x:273,y:24,width:76,height:43),target:self,action:#selector(readScore),solid:false)
        scoreButton.toolTip="打开最后一首的吉他谱 PDF"
        page.addSubview(scoreButton);scoreButton.isHidden=true
        page.addSubview(folderButton);page.addSubview(playButton);playButton.isHidden=true
        #if VERIFY
        testing=true;capture("start")
        if let key=ProcessInfo.processInfo.environment["TEST_KEY"],let index=keys.firstIndex(of:key){keyMenu.selectItem(at:index)}
        if let mode=ProcessInfo.processInfo.environment["TEST_SCOPE"],let index=Int(mode){scope.selectItem(at:index)}
        if let id=ProcessInfo.processInfo.environment["TEST_SCORE"],let index=Int(id){scoreType.selectedSegment=index}
        if ProcessInfo.processInfo.environment["TEST_PICK"]=="1"{style.selectedSegment=1}
        settingsChanged();capture("selected")
        let args=CommandLine.arguments.dropFirst().map{URL(fileURLWithPath:$0)}
        if args.isEmpty{NSApp.terminate(nil);return};waiting=args
        #else
        window.makeKeyAndOrderFront(nil);NSApp.activate(ignoringOtherApps:true)
        #endif
        drainQueue()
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
        includeLyrics.isEnabled=withScore;scoreType.isEnabled=withScore
        lossless.isEnabled = process==nil && scope.indexOfSelectedItem != 1
        if scope.indexOfSelectedItem == 1 {lossless.state = .off}
        guard process==nil, output==nil else{return}
        let mode=scope.indexOfSelectedItem
        let kind=scoreType.selectedSegment
        let name=["弹唱谱","旋律六线谱","双吉他谱"][kind]
        let desc=["和弦图、伴奏六线谱和旋律简谱","主旋律的弦号、品位、节奏和演奏技巧","旋律和伴奏分别用两行六线谱表示"][kind]
        report.stringValue=["演奏版 + 伴奏版 + "+name,name+" PDF","演奏版 + 伴奏版"][mode]
        details.stringValue=mode==2 ? "320 kbps MP3  ·  保留编配文件" : desc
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
        cancelButton.isEnabled=true;drop.enabled = !isBusy
        fingers.isEnabled = !isBusy;style.isEnabled = !isBusy;quick.isEnabled = !isBusy
        keyMenu.isEnabled = !isBusy;scope.isEnabled = !isBusy
        scoreType.isEnabled = !isBusy && scope.indexOfSelectedItem != 2
        includeLyrics.isEnabled=scoreType.isEnabled
        lossless.isEnabled = !isBusy && scope.indexOfSelectedItem != 1
        hint.frame.origin.y=isBusy ? 86:79
    }
    private func drainQueue(){
        guard process==nil, !choosing, !waiting.isEmpty else {return}
        let files=waiting
        waiting.removeAll()
        start(files)
    }

    // All entry points, including Finder and reloaded JSON, go through this
    // sheet. Nothing is rendered or written until the user confirms a folder.
    private func start(_ urls:[URL]) {
        guard !urls.isEmpty else {return}
        if process != nil || choosing {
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
        if lyrics.isEmpty, let selected=pendingLyrics {lyrics.append(selected)}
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
        picked(URL(fileURLWithPath:path,isDirectory:true),for:items)
        #else
        panel.beginSheetModal(for:window) { [weak self] result in
            let folder = result == .OK ? panel.url : nil
            DispatchQueue.main.async { self?.picked(folder,for:items) }
        }
        #endif
    }

    private func picked(_ folder:URL?, for urls:[URL]) {
        choosing=false
        guard let folder=folder else {
            if pendingLyrics != nil {
                pendingLyrics=nil;heading.stringValue="把 MP3 拖到这里"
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
        if scope.indexOfSelectedItem != 2 {
            args += ["--score",["song","lead","duo"][scoreType.selectedSegment]]
            if includeLyrics.state != .on {args.append("--no-lyrics")}
        }
        if scope.indexOfSelectedItem == 0 {args.append("--tab")}
        if scope.indexOfSelectedItem == 1 {args.append("--tab-only")}
        if lossless.state == .on && scope.indexOfSelectedItem != 1 {args.append("--flac")}
        if quick.state == .on {args.append("--quick")}
        #if VERIFY
        args.append("--quick")
        #endif
        args += ["-o",folder.path]
        p.arguments=args+["--"]+urls.map{$0.path};p.standardOutput=stream;p.standardError=stream
        p.standardInput=FileHandle.nullDevice;p.currentDirectoryURL=base
        do { try p.run() } catch {
            alert("无法打开转换引擎。请保留工坊文件夹和运行环境。\n\(error.localizedDescription)")
            drainQueue();return
        }
        destination=folder;pendingLyrics=nil
        stopped=false;total=urls.filter{$0.pathExtension.lowercased() != "lrc"}.count;success=0;errors=[];output=nil;latest="";summary=""
        madePDF=false;madeAudio=false;scoreButton.isHidden=true
        report.frame.size.width=314;details.frame.size.width=324
        process=p;busy(true);playButton.isHidden=true;meter.doubleValue=0;report.stringValue="正在转换 1 / \(total)"
        details.stringValue="导出到："+destination.lastPathComponent
        folderButton.toolTip=destination.path
        heading.stringValue=urls[0].lastPathComponent;hint.stringValue="正在准备本地引擎…"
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
        if stopped{return}
        let n=msg["current"] as? Int ?? 1, percent=msg["percent"] as? Int ?? 0
        let text=msg["text"] as? String ?? ""
        if msg["error"] as? Bool == true {errors.append(text);return}
        heading.stringValue=msg["name"] as? String ?? "";hint.stringValue="\(text)   ·   \(percent)%"
        report.stringValue="正在转换 \(n) / \(total)";meter.doubleValue=Double((n-1)*100+percent)/Double(total)
        if let path=msg["folder"] as? String {
            madePDF=msg["tab"] as? Bool ?? false;madeAudio=msg["audio"] as? Bool ?? true
            output=URL(fileURLWithPath:path);success+=1;summary=text;latest=msg["song"] as? String ?? ""
        }
        #if VERIFY
        if percent==50{capture("working")}
        #endif
    }
    func finish(_ status:Int32) {
        busy(false);process=nil;playButton.isHidden = !madeAudio
        scoreButton.isHidden = !madePDF
        scoreButton.frame.origin.x=madeAudio ? 273 : 355
        report.frame.size.width=madePDF && madeAudio ? 234 : 314
        details.frame.size.width=madePDF && madeAudio ? 234 : 314
        heading.stringValue="把 MP3 拖到这里";hint.stringValue="自动匹配同名 LRC，也可以将歌词和音频一起拖入"
        if stopped {waiting=[];report.stringValue="转换已停止";details.stringValue="已完成的文件会保留。"}
        else if status==0 && success==total {
            report.stringValue=success==1 ? "完成 · "+latest : "已完成 \(success) 首"
            details.stringValue=success==1 ? summary : "可查看最后一首或全部成品。"
        } else {
            report.stringValue="完成 \(success) / \(total) 首";details.stringValue="部分文件未能转换，请检查音频。"
            alert(errors.isEmpty ? "引擎未能运行。请检查本机项目目录及运行环境。" : errors.prefix(5).joined(separator:"\n"))
        }
        #if VERIFY
        if let url=output { precondition(url.deletingLastPathComponent().standardizedFileURL.path==destination.standardizedFileURL.path) }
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
