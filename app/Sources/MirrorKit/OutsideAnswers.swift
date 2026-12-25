// What the app itself tells an outside agent. English, because an agent reads it. Each says what to do next.

extension AgentAnswer {
    static func phoneNotReady(_ problem: String) -> AgentAnswer { failed("PHONE_NOT_READY", problem) }

    static let phoneGone = phoneNotReady(
        "The person ended mirroring or went to another phone. "
            + "Call phone_status to see what is there now.")

    static let phoneGoneBeforeHelp = phoneNotReady(
        "The person ended mirroring or went to another phone. \(helpUnanswered) "
            + "Call phone_status to see what is there now.")

    /// The helper let go of the phone for a moment. The next call takes it again.
    static let cutOff = phoneNotReady("The connection to the phone broke for a moment. Try again in a few seconds.")

    var speaksOfTakeover: Bool {
        if case .failed(let error) = result { error.code == "HUMAN_TAKEOVER" } else { false }
    }

    static let waitsForConsent = failed(
        "CONSENT_PENDING",
        "AgentMobile asks the person at the Mac whether you may use the phone. There is no answer yet and nothing was "
            + "done. Call the same tool again to go on waiting.")

    static let waitsToGoOn = failed(
        "CONSENT_PENDING",
        "The person may have used the phone since you last did, so AgentMobile asks them whether you may go on. There is no "
            + "answer yet and nothing was done. Call the same tool again to go on waiting.")

    static let refused = failed(
        "CONSENT_DENIED",
        "The person refused. Do not ask again. They are asked once more only after your connection was restarted.")

    /// Continue or Allow came, but the agent would give up before this call could end.
    static let allowedLate = failed(
        "CONSENT_PENDING", "The person has allowed it now. Nothing was done yet. Call the same tool again.")

    static func lookingOnly(_ tool: String, _ buttons: OutsideAgent.Buttons) -> AgentAnswer {
        failed("NOT_PERMITTED",
               "The person allowed you to look, not to act, and \(tool) acts. Nothing was done. Tell them what you want "
                   + "to do. To allow it they press \(buttons.stop) or \(buttons.disconnect) next to your name in AgentMobile. "
                   + "After that you ask them anew.")
    }

    static let busyWithSkydive = failed(
        "DEVICE_BUSY", "Skydive, the AI inside AgentMobile, is using the phone. Try again after the person closed it.")

    /// The other one keeps the phone also while it does nothing.
    static func busyWithAnother(_ buttons: OutsideAgent.Buttons) -> AgentAnswer {
        failed("DEVICE_BUSY",
               "Another agent has the phone, maybe without using it. Do not keep trying. The person can press "
                   + "\(buttons.stop) or \(buttons.disconnect) next to its name in AgentMobile, then call again.")
    }

    static func takenOver(_ buttons: OutsideAgent.Buttons) -> AgentAnswer {
        failed("HUMAN_TAKEOVER",
               "The person took over the phone and you cannot see it. Do not retry. End your turn and tell them which "
                   + "step you had reached. They press \(buttons.goOn) in AgentMobile to let you go on.")
    }

    /// The person pressed Continue already, or answered a request for help.
    static let fromBefore = failed(
        "HUMAN_TAKEOVER",
        "You sent this call before the person let you go on with the phone. It was not done, because the screen may be another "
            + "one by now. Look at the screen before you act again.")

    /// `step`: where a batch was.
    static func interrupted(_ tool: String, mayHaveActed: Bool, at step: Step? = nil, _ buttons: OutsideAgent.Buttons) -> AgentAnswer {
        failed("HUMAN_TAKEOVER",
               "The person took over the phone during \(tool)."
                   + (mayHaveActed ? " \(reached(tool, step))" : "")
                   + " Do not retry. End your turn and tell them which step you had reached. They press \(buttons.goOn) in "
                   + "AgentMobile to let you go on.")
    }

    /// In a batch, counted from 1.
    struct Step {
        var number: Int
        var all: Int

        fileprivate var reached: String {
            "It was at step \(number) of \(all), which may or may not have reached the phone."
                + (number > 1 ? " The steps before it were done." : "")
        }
    }

    /// The helper says it when a batch did not come to its end.
    var step: Step? {
        guard case .failed(let error) = result, let number = error.data?["step"]?.number,
              let all = error.data?["steps"]?.number else { return nil }
        return Step(number: Int(number), all: Int(all))
    }

    private static func reached(_ tool: String, _ step: Step? = nil) -> String {
        step?.reached ?? "It may or may not have reached the phone."
            + (tool == AgentTool.batch.rawValue ? " You cannot know which of its steps were done." : "")
    }

    /// `action`: what may have reached the phone before that. `other`: the same, of an ask that nobody waited for.
    /// `isHelping`: the person was asked for help and had not answered.
    static func stopped(during action: String?, at step: Step? = nil, and other: String? = nil, isHelping: Bool = false,
                        _ buttons: OutsideAgent.Buttons) -> AgentAnswer {
        failed("HUMAN_TAKEOVER",
               "The person quit AgentMobile or pressed \(buttons.stop)"
                   + (action.map { " during \($0). \(reached($0, step))" } ?? (isHelping ? "." : ". Nothing was done for this call."))
                   + (isHelping ? " \(helpUnanswered)" : "")
                   + (other.map { " This also ended \($0), which may or may not have reached the phone." } ?? "")
                   + " Do not retry. End your turn and tell them which step you had reached. Another call asks them "
                   + "whether you may use the phone again.")
    }

    /// It stood in line behind the call that quitting ended.
    static let notBegun = failed(
        "HUMAN_TAKEOVER",
        "The person quit AgentMobile before this call began. Nothing was done. Do not retry. End your turn and tell them "
            + "which step you had reached.")

    static func unknownOutcome(_ tool: String, at step: Step? = nil) -> AgentAnswer {
        failed("UNKNOWN_OUTCOME",
               "The connection broke during \(tool). \(reached(tool, step)) Look at the screen before you do it again.")
    }

    static func timeout(_ tool: String, mayHaveActed: Bool) -> AgentAnswer {
        mayHaveActed
            ? failed("UNKNOWN_OUTCOME", "\(tool) did not come to an end in time. \(reached(tool)) Look at the screen before "
                + "you do it again.")
            : failed("TIMEOUT", "\(tool) did not come to an end in time. Nothing was changed on the phone.")
    }

    // MARK: ask_human

    static let noReason = failed("INVALID_ARGUMENT", "ask_human needs a reason: what the person has to do on the phone.")

    static func unknownHandoff(_ id: String, _ tool: String) -> AgentAnswer {
        failed("INVALID_ARGUMENT",
               "There is no handoff_id “\(id)”, or it was over more than 10 minutes ago. Call \(tool) without one to ask "
                   + "the person.")
    }

    static func handedOver(_ id: String) -> AgentAnswer {
        failed("CONSENT_PENDING",
               "The person is doing something on the phone for you. Until they are done you can neither look nor act. "
                   + "Call ask_human with handoff_id “\(id)” to wait for them.", data: ["handoff_id": .string(id)])
    }

    static func stillHandedOver(_ id: String) -> AgentAnswer {
        handoff(id, "waiting", "The person is not done yet. Call ask_human with handoff_id “\(id)” to go on waiting.")
    }

    static func helped(_ id: String) -> AgentAnswer {
        handoff(id, "done", "The person says it is done. Look at the screen before you go on.")
    }

    static func notHelped(_ id: String) -> AgentAnswer {
        handoff(id, "refused", "The person did not do it. Find another way, or end your turn and tell them what is missing.")
    }

    static func nobodyHelped(_ id: String) -> AgentAnswer {
        failed("TIMEOUT", "Nobody answered within 10 minutes, so nobody knows whether it was done. End your turn and tell the person "
                   + "what you wait for.", data: ["handoff_id": .string(id)])
    }

    private static let helpUnanswered = "They had not answered your request for help, so nobody knows whether it was done."

    static let skydiveBeforeHelp = failed(
        "DEVICE_BUSY",
        "The person opened Skydive, the AI inside AgentMobile, before they answered, so nobody knows whether it was done. Look at "
            + "the screen when you may use the phone again, or call ask_human without a handoff_id to ask them again.")

    static func handoff(_ id: String, _ state: String, _ text: String) -> AgentAnswer {
        AgentAnswer(.done(["handoff_id": .string(id), "state": .string(state)], text: text))
    }
}

// MARK: - phone_status

extension OutsideAgent {
    /// What one agent may do right now, as it is told without asking a person.
    public enum Access: String, Sendable {
        case none, asking, view, act, paused, refused, busy
        case handedOver = "handed_over"
        case asksAgain = "asks_again"

        public func sentence(_ buttons: Buttons) -> String {
            switch self {
            case .none: "The person stopped you. The next other call asks them whether you may use it again."
            case .asking: "AgentMobile is asking the person whether you may use it."
            case .view: "You may look at it, not act."
            case .act: "You may look at it and act."
            case .paused: "The person took over. They press \(buttons.goOn) in AgentMobile to let you go on."
            case .refused: "The person refused to let you use it."
            case .busy:
                "Skydive or another agent has it. The person can close Skydive, or press \(buttons.stop) or "
                    + "\(buttons.disconnect) next to the name of the other agent in AgentMobile."
            case .handedOver: "The person is doing something on it for you. Wait with ask_human."
            case .asksAgain: "The person may have used the phone since you last did. The next call asks them whether you may go on."
            }
        }
    }

    public func access(of client: Client) -> Access {
        if refused.contains(client.id) { return .refused }
        if skydiveIsOpen || self.client.map({ $0.id != client.id }) == true { return .busy }
        switch state {
        case .none: return stops[client.id] == nil ? .act : .none
        case .checking: return stops[client.id] == nil ? .act : .asking
        case .asking: return .asking
        case .standby(touched: true): return .asksAgain
        case .active, .standby: return level == .act ? .act : .view
        case .paused: return .paused
        case .handedOver: return .handedOver
        }
    }
}
