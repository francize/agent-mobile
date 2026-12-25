import Foundation
import MirrorKit

/// What of a call only this app can do, because it has the picture and the helper has not: recognize words, find them
/// again, and tell whether the picture changed where there are no controls. All of it runs beside the main thread.
/// The state machine drops an answer that comes too late, and `forgetCall` ends what still runs.
extension AppModel {
    /// Large enough to read, small enough for the context of an agent.
    static let agentImage = (longSide: 1600, quality: 0.8)
    /// Between two looks at a picture that is to change.
    private static let lookAgain = Duration.milliseconds(300)
    /// The same while a finger is about to land. A new frame costs a few milliseconds beside the main thread.
    private static let compareAgain = Duration.milliseconds(50)

    // MARK: Before the helper has the call

    /// False: nothing in it is about the picture.
    func beginsWithPicture(_ call: OutsideAgent.Call, _ grant: UInt64) -> Bool {
        if call.tool == AgentTool.observe.rawValue, call.args["source"] == "ocr" {
            recognize(call.id, grant)
        } else if call.tool == AgentTool.waitFor.rawValue, let word = PicturePlaces.ref(call.args["target"]) {
            work(on: call.id, grant) { try await $0.waitFor(word.ref, of: word.id, call.args) }
        } else if PicturePlaces.areIn(call.args) {
            locate(call, grant)
        } else {
            return false
        }
        return true
    }

    private func locate(_ call: OutsideAgent.Call, _ grant: UInt64, hasRead: Bool = false) {
        let moment = pipeline.moment
        outsideCalls[call.id]?.work = Task {
            let located = await Self.located(call.args, words, moment)
            // The person may have taken over, or the agent does not want it any more.
            guard outsideCalls[call.id] != nil else { return }
            do {
                let args = try located.get()
                if !hasRead, PicturePlaces.beginWithText(call.tool, call.args) { return readFirst(call, grant) }
                // Or they took back a permission.
                pass(call.id, grant, call.tool, try allowed(call.tool, args))
            } catch { return tellOutside(.finished(call.id, grant: grant, Self.failed(error))) }
            if PicturePlaces.beginWithFinger(call.tool, call.args) { await watch(call, since: moment) }
        }
    }

    private static func located(_ args: JSON, _ words: ScreenText, _ moment: FrameMoment?) async -> Result<JSON, Error> {
        await Task.detached(priority: .userInitiated) {
            Result {
                guard let moment else { throw ToolError.noPicture }
                return try PicturePlaces(words: words, frame: moment.now).located(args)
            }
        }.value
    }

    /// Nobody can tell by the picture when a text goes in, see `beginWithText`. So this gets out of the way what may take
    /// seconds before it, the start of the Runner and an app that hangs, and then the picture is compared once more. The
    /// helper reads again before it types, and only that moment stays open.
    private func readFirst(_ call: OutsideAgent.Call, _ grant: UInt64) {
        let id = nextOutsideID()
        outsideCalls[call.id]?.reading = (id, { [weak self] in self?.goOn(with: call, grant, after: $0) })
        send(.outsideCall(id: id, grant: grant, tool: AgentTool.observe.rawValue, args: [:]))
    }

    /// Whatever kept the helper from reading, it says so again when it is to type.
    private func goOn(with call: OutsideAgent.Call, _ grant: UInt64, after reading: ToolResult) {
        // But not when the phone is gone. With this number it could only say that somebody took the phone.
        guard outside.grant != grant, reading.error != nil else { return locate(call, grant, hasRead: true) }
        tellOutside(.finished(call.id, grant: grant, AgentAnswer(reading)))
    }

    /// Whether this was one of those.
    func endsReading(_ id: UInt64, _ result: ToolResult) -> Bool {
        guard let (number, call) = outsideCalls.first(where: { $1.reading?.id == id }) else { return false }
        outsideCalls[number]?.reading = nil
        call.reading?.then(result)
        return true
    }

    /// The helper reads the screen before the finger lands, for seconds when an app hangs, and it does not know the
    /// picture. So this goes on comparing until then. `forgetCall` and the result end it.
    private func watch(_ call: OutsideAgent.Call, since checked: FrameMoment?) async {
        var last = checked
        while true {
            try? await Task.sleep(for: Self.compareAgain)
            guard outsideCalls[call.id]?.hasTouched == false, !Task.isCancelled else { return }
            guard let moment = pipeline.moment, moment.now !== last?.now else { continue }
            last = moment
            // The finger may have landed meanwhile, and then this is what it did.
            guard case .failure(let error) = await Self.located(call.args, words, moment), !Task.isCancelled,
                  outsideCalls[call.id]?.hasTouched == false else { continue }
            outsideCalls[call.id]?.whyStale = error as? ToolError
            return cancelAtHelper(call.id)
        }
    }

    /// `agent.touch` comes before the answer of a call that was cancelled, so it is known whether the finger was first.
    func orStale(_ result: ToolResult, _ call: OutsideCall) -> ToolResult {
        guard let error = call.whyStale else { return result }
        if call.hasTouched { return .failed(.changedUnderFinger) }
        return result.error?.code == "CANCELLED" ? .failed(error) : result
    }

    /// The helper reads the screen before it acts, so this is only the picture before the action for one that touches
    /// nothing. For the others `outsideTouched` has a better one.
    func pass(_ id: UInt64, _ grant: UInt64, _ tool: String, _ args: JSON) {
        outsideCalls[id]?.before = pipeline.moment
        send(.outsideCall(id: id, grant: grant, tool: tool, args: args))
    }

    /// The finger of the agent. The phone heard of it just now and what it does takes longer to get here, so the newest
    /// frame of that moment is the last one from before the action.
    func outsideTouched(_ grant: UInt64, _ phase: TouchPhase, _ point: CGPoint, _ moment: FrameMoment?) {
        // Another grant: this is what was left of a call that was cancelled just before this one began.
        if phase == .down, grant == outside.grant, let call = outside.running, outsideCalls[call.id]?.hasTouched == false {
            outsideCalls[call.id]?.hasTouched = true
            if PictureNews.beginsWithFinger(call.args) { outsideCalls[call.id]?.before = moment }
        }
        agentTouched(phase, point)
    }

    // MARK: After the helper has answered

    /// False: the picture has nothing to add.
    func endsWithPicture(_ result: ToolResult, _ id: UInt64, _ grant: UInt64) -> Bool {
        guard let call = outsideCalls[id] else { return false }
        if call.step.tool == .observe {
            if hasNoControls(result, grant) {
                recognize(id, grant, insteadOf: result)
                return true
            }
            guard call.wantsImage, case .done = result else { return false }
            work(on: id, grant) { AgentAnswer(result, image: try await $0.image(of: $0.pipeline.moment)) }
            return true
        }
        guard result.hasUncovered else { return false }
        let (before, after) = (call.before, pipeline.moment)
        work(on: id, grant) { _ in
            await Task.detached(priority: .userInitiated) {
                AgentAnswer(PictureNews.told(in: result, before: before, after: after).forAgent)
            }.value
        }
        return true
    }

    /// Nor could they be read. What a person has to do about the Runner first is no such case, and neither is a phone
    /// that is gone: then the helper took the grant back before it said so.
    private func hasNoControls(_ result: ToolResult, _ grant: UInt64) -> Bool {
        switch result {
        case .done(let ok, _): return ok["elements"] == []
        case .failed(let error):
            return ["TREE_BUSY", "APP_NOT_RESPONDING", "UNSUPPORTED", "PHONE_NOT_READY"].contains(error.code)
                && outside.grant == grant
        }
    }

    // MARK: Words in the picture

    /// The first use on a Mac takes up to a minute. That can pass while the agent still reads its first screen.
    func warmUpWords() {
        Task.detached(priority: .utility) { [words] in await words.warmUp() }
    }

    /// Whoever had the phone in the meantime, the agent does not go on with what it saw before.
    func forgetWordsOfOthers() {
        switch outside.state {
        case .active, .standby(touched: false): break
        default: words.forget()
        }
        if !outside.isAdmitted { words.forgetSecrets() }
    }

    /// The helper hides them in the controls, but it never sees what is recognized in the picture.
    func hideSecrets(of call: OutsideAgent.Call) {
        let steps = call.args["steps"]?.array ?? [["tool": .string(call.tool), "args": call.args]]
        for step in steps where step["tool"]?.string == AgentTool.typeText.rawValue && step["args"]?["secret"]?.bool == true {
            if let text = step["args"]?["text"]?.string { words.hide(text) }
        }
    }

    private func recognize(_ id: UInt64, _ grant: UInt64, insteadOf tree: ToolResult? = nil) {
        let wantsImage = outsideCalls[id]?.wantsImage == true
        work(on: id, grant) { try await $0.recognized(insteadOf: tree, wantsImage) }
    }

    private func recognized(insteadOf tree: ToolResult?, _ wantsImage: Bool) async throws -> AgentAnswer {
        guard let moment = pipeline.moment else { return AgentAnswer(tree ?? .failed(ToolError.noPicture)) }
        let image = wantsImage ? try await image(of: moment) : nil
        do {
            let seen = try await words.observe(moment.now)
            return AgentAnswer(seen.result(because: tree?.whyNoControls, hasImage: image != nil), image: image)
        } catch let error as ToolError {
            guard let image else { return withoutWords(tree, error) }
            return try await onlyPicture(moment, image, insteadOf: tree, error)
        }
    }

    /// What the helper said is still true.
    private func withoutWords(_ tree: ToolResult?, _ error: ToolError) -> AgentAnswer {
        switch tree {
        case .done(let ok, let text): return AgentAnswer(.done(ok, text: "\(text)\n\(error.message)"))
        case .failed(var first):
            first.message += " \(error.message)"
            return AgentAnswer(.failed(first))
        case nil: return AgentAnswer(.failed(error))
        }
    }

    /// With an id, or the agent could not point at anything in it.
    private func onlyPicture(_ moment: FrameMoment, _ image: Data, insteadOf tree: ToolResult?,
                             _ error: ToolError) async throws -> AgentAnswer {
        let note = "The words in the picture were not recognized\(error.code == "TIMEOUT" ? " in time" : "")."
        if case .done(let ok, let text) = tree { return AgentAnswer(.done(ok, text: "\(text)\n\(note)"), image: image) }
        let seen = try await words.keep(moment.now)
        let text = "\(seen.title), only a picture\(tree.map { ", because \($0.whyNoControls)" } ?? ""). \(note) "
            + TextObservation.howToPoint
        return AgentAnswer(.done(["observation_id": .string(seen.id), "screen": seen.screen], text: text), image: image)
    }

    private func image(of moment: FrameMoment?) async throws -> Data {
        guard let moment, let image = try? await FramePipeline.jpeg(
            of: moment.now, longSide: Self.agentImage.longSide, quality: Self.agentImage.quality) else { throw ToolError.noPicture }
        return image
    }

    /// `wait_for` with a ref of recognized words. The helper cannot see them. A reading that failed says nothing about
    /// them, so the same picture is read again.
    private func waitFor(_ ref: String, of id: String, _ args: JSON) async throws -> AgentAnswer {
        let (label, gone) = (try words.label(ref, of: id), args["gone"]?.bool == true)
        let seconds = min(max(args["timeout_s"]?.number ?? 10, 0), 50)
        let end = uptime() + seconds
        var (last, failure): (FrameMoment?, ToolError?)
        while true {
            guard let moment = pipeline.moment else { throw ToolError.noPicture }
            if moment.now !== last?.now {
                do {
                    let next = { [pipeline] in pipeline.moment?.now }
                    if let seen = try await words.observe(moment.now, once: label, areGone: gone, next: next) {
                        return AgentAnswer(seen.result())
                    }
                    (last, failure) = (moment, nil)
                } catch let error as ToolError { failure = error }
            }
            guard uptime() < end else { throw failure ?? ToolError.stillWaiting(label, gone, seconds) }
            try await Task.sleep(for: Self.lookAgain)
        }
    }

    // MARK: Beside the main thread

    private func work(on id: UInt64, _ grant: UInt64, _ look: @escaping @MainActor (AppModel) async throws -> AgentAnswer) {
        outsideCalls[id]?.work = Task { [weak self] in
            guard let self else { return }
            let answer: AgentAnswer
            do { answer = try await look(self) } catch { answer = Self.failed(error) }
            tellOutside(.finished(id, grant: grant, answer))
        }
    }

    /// Anything else is a task that was cancelled, and nobody reads the answer of that.
    private static func failed(_ error: Error) -> AgentAnswer { AgentAnswer(.failed(error as? ToolError ?? .noPicture)) }
}

extension HelperEvent {
    var isAgentLanding: Bool { if case .outsideTouch(_, .down, _, _) = self { true } else { false } }
}

extension ToolResult {
    var error: ToolError? { if case .failed(let error) = self { error } else { nil } }

    /// In the middle of a sentence.
    fileprivate var whyNoControls: String {
        switch self {
        case .failed(let error): return "the controls could not be read (\(error.code): \(error.message))"
        case .done(let ok, _): return "\(ok["app"]?["name"]?.string ?? "the screen") has no controls that can be read"
        }
    }
}

extension ToolError {
    fileprivate static let noPicture = ToolError(
        code: "PHONE_NOT_READY", message: "There is no picture of the phone right now. Try again in a few seconds.")

    fileprivate static let changedUnderFinger = ToolError(
        code: "UNKNOWN_OUTCOME", message: "The picture changed just before the finger went down, so it may have hit something else "
            + "than you meant. Look at the screen before you go on.")

    fileprivate static func stillWaiting(_ label: String, _ gone: Bool, _ seconds: Double) -> ToolError {
        ToolError(code: "TIMEOUT", message: "“\(label)” \(gone ? "is still in the picture" : "did not come into the picture") "
            + "after \(String(format: "%g", seconds)) s. Call wait_for again to go on waiting, or observe to see what is there.")
    }
}
