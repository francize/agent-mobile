import MirrorKit
import SwiftUI

/// Questions of an outside agent, over the top of the stage. The phone does not move for them.
struct OutsideCards: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group {
            if let client = model.outside.client {
                switch model.outside.state {
                case .asking: ConsentCard(client: client).id(client.id).transition(transition)
                case .handedOver(let handoff):
                    HandoffCard(client: client, handoff: handoff).id(handoff.id).transition(transition)
                default: EmptyView()
                }
                if let ask = model.outside.ask, case .asking(let app) = ask.phase {
                    AskCard(client: client, ask: ask, app: app).id(ask.id).transition(transition)
                }
                if let ask = model.outside.ask, let app = ask.agreedTo {
                    AskPill(ask: ask, app: app).transition(transition)
                } else if model.showsPausedPill {
                    // Not both: they would cover what the person took over to use, and the strip says it as well.
                    PausedPill(client: client).transition(transition)
                }
            }
        }
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: model.outside.state)
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: model.showsPausedPill)
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: model.outside.ask?.phase)
    }

    private var transition: AnyTransition { reduceMotion ? .opacity : .opacity.combined(with: .offset(y: -6)) }
}

/// For an agent that the person stopped and that calls again: who asks, what it gets, and three answers. None of them is
/// the default, because the card may come while the person is typing.
struct ConsentCard: View {
    @Environment(AppModel.self) private var model
    let client: OutsideAgent.Client

    var body: some View {
        OutsideCard(symbol: "link", title: L("outside.card.title", client.shownName), label: L("outside.a11y.card")) {
            if !client.launcher.isEmpty {
                Text(L("outside.card.launcher", client.launcher)).foregroundStyle(Theme.text)
            }
            Text(L(model.isVirtual ? "outside.card.virtual" : "outside.card.detail"))
            Text(L("outside.card.stop"))
        } buttons: {
            PillButton(title: L("outside.card.refuse"), color: Theme.barButton) { model.tellOutside(.refuse) }
                .help("Esc")
            Spacer(minLength: 8)
            AgreeButton(title: L("outside.card.view"), color: Theme.barButton) { model.tellOutside(.allow(.view)) }
            AgreeButton(title: L("outside.card.act"), color: Theme.accent) { model.tellOutside(.allow(.act)) }
        }
    }
}

/// The agent needs a hand: a passcode, Face ID. Touching the phone meanwhile is what it asked for.
struct HandoffCard: View {
    static let foldedWidth: CGFloat = 420
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let client: OutsideAgent.Client
    let handoff: OutsideAgent.Handoff

    private var isFolded: Bool { model.isFolded(handoff) }
    private var title: String { L("outside.help.title", client.shownName) }

    var body: some View {
        if isFolded { line } else { card.overlay(alignment: .topTrailing) { arrow.padding(8) } }
    }

    private var card: some View {
        OutsideCard(symbol: "person.fill", title: title, label: L("outside.a11y.card")) {
            Text(handoff.reason).foregroundStyle(Theme.text)
            Text(L("outside.help.detail"))
        } buttons: {
            refuse
            Spacer(minLength: 8)
            done
        }
    }

    private var line: some View {
        HStack(spacing: 8) {
            CardTitle(symbol: "person.fill", title: title).lineLimit(1).truncationMode(.middle).help(handoff.reason)
            Spacer(minLength: 0)
            refuse
            done
            arrow
        }
        .padding(.leading, 16)
        .padding([.vertical, .trailing], 8)
        .frame(maxWidth: Self.foldedWidth)
        .modifier(CardBody(label: L("outside.a11y.card")))
    }

    private var refuse: some View {
        PillButton(title: L("outside.card.refuse"), color: Theme.barButton) { model.tellOutside(.handoffRefused) }
    }

    private var done: some View {
        AgreeButton(title: L("outside.help.done"), color: Theme.accent) { model.tellOutside(.handoffDone) }
    }

    private var arrow: some View {
        let label = L(isFolded ? "outside.help.unfold" : "outside.help.fold")
        return Button {
            withAnimation(reduceMotion ? Motion.reduced : Motion.swap) { model.foldOrUnfold(handoff) }
        } label: {
            Image(systemName: isFolded ? "chevron.down" : "chevron.up")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(Theme.secondary)
                .frame(width: Metrics.hit, height: Metrics.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
    }
}

/// Gives an agent something. A click counts only after a moment: one that was on its way when the card came up, such as
/// the second of a double click, was meant for what was there before. Each card needs an identity of its own for that.
struct AgreeButton: View {
    /// In seconds. Longer than a double click.
    static let grace = 0.7
    let title: String
    let color: Color
    let action: () -> Void
    @State private var counts = Double.infinity

    var body: some View {
        PillButton(title: title, color: color) { if uptime() >= counts { action() } }
            .onAppear { counts = uptime() + Self.grace }
    }
}

struct OutsideCard<Details: View, Buttons: View>: View {
    let symbol: String
    let title: String
    let label: String
    @ViewBuilder let details: Details
    @ViewBuilder let buttons: Buttons

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            CardTitle(symbol: symbol, title: title).fixedSize(horizontal: false, vertical: true)
            Group { details }
                .font(.system(size: 12))
                .foregroundStyle(Theme.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) { buttons }.padding(.top, 4)
        }
        .padding(16)
        .frame(width: 360, alignment: .leading)
        .modifier(CardBody(label: label))
    }
}

private struct CardTitle: View {
    let symbol: String
    let title: String

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: symbol)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(Theme.accent)
                .accessibilityHidden(true)
            Text(title)
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(Theme.text)
                .accessibilityAddTraits(.isHeader)
        }
    }
}

private struct CardBody: ViewModifier {
    let label: String

    func body(content: Content) -> some View {
        content
            .background(FloatingBackground(radius: 14))
            // A click beside the buttons must not tap the phone below.
            .contentShape(Rectangle())
            .onTapGesture {}
            .accessibilityElement(children: .contain)
            .accessibilityLabel(label)
    }
}

/// Goes away by itself and lets every click through: the person took over to use what is below.
struct PausedPill: View {
    let client: OutsideAgent.Client

    var body: some View {
        StagePill(title: L("outside.pill.title", client.shownName), detail: L("outside.pill.detail"))
    }
}

/// One or two lines about an agent that ask nothing.
struct StagePill: View {
    let title: String
    let detail: String?

    var body: some View {
        VStack(spacing: 2) {
            Text(title)
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Theme.text)
            if let detail {
                Text(detail)
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.secondary)
            }
        }
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .frame(maxWidth: 360)
        .background(FloatingBackground(radius: 16))
        .allowsHitTesting(false)
        .accessibilityElement(children: .combine)
    }
}
