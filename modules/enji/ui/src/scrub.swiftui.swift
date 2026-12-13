import SwiftUI
#if os(watchOS)
import AVFAudio
import Combine
import Foundation

// Scroll only when the title actually exceeds its lane. Stop redrawing on wrist down.
private struct EnjiTitle: View {
    let text: String
    @Environment(\.isLuminanceReduced) private var dim
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reduce
    @State private var width: CGFloat = 0
    @State private var start = Date()

    var body: some View {
        GeometryReader { area in
            let travel = max(0, width - area.size.width)
            let still = dim || reduce || phase != .active || travel < 1
            TimelineView(.animation(minimumInterval: 1.0 / 24, paused: still)) { tick in
                let span = Double(travel) / 24 + 1.6
                let t = tick.date.timeIntervalSince(start).truncatingRemainder(dividingBy: span * 2)
                let x = min(travel, CGFloat(max(0, min(t, 2 * span - t) - 0.8) * 24))
                Text(verbatim: text)
                    .font(.system(size: 18, weight: .bold, design: .rounded))
                    .fixedSize()
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                    .offset(x: travel > 0 ? (still ? 0 : -x) : (area.size.width - width) / 2)
                    .frame(width: area.size.width, height: area.size.height, alignment: .leading)
            }
        }.clipped()
    }
}

private struct EnjiOutput: View {
    let props: WatchScrubNativeProps
    @State private var output = ""
    private func refresh() {
        output = AVAudioSession.sharedInstance().currentRoute.outputs.map { $0.portName }.joined(separator: ", ")
    }
    var body: some View {
        ScrollView {
            VStack(spacing: 10) {
                Image(systemName: output.lowercased().contains("airpods") ? "airpods" : "airplayaudio")
                    .font(.system(size: 34, weight: .medium)).foregroundStyle(.orange)
                Text(verbatim: output.isEmpty ? props.route : output).font(.headline)
                Text(verbatim: props.hint).font(.footnote).foregroundStyle(.secondary)
            }.multilineTextAlignment(.center).padding(.horizontal, 6)
        }
        .onAppear { refresh() }
        .onReceive(NotificationCenter.default.publisher(for: AVAudioSession.routeChangeNotification)
            .receive(on: RunLoop.main)) { _ in refresh() }
    }
}
#endif

struct WatchScrubNativeView: View {
    let props: WatchScrubNativeProps
    let actions: WatchScrubNativeActions
    let theme: BernNativeTheme

    #if os(watchOS)
    @FocusState private var focused: Bool
    @State private var outputOpen = false
    @State private var titleOpen = false
    @State private var preview: Double?
    @State private var pending: Task<Void, Never>?
    private let amber = Color(red: 1, green: 0.56, blue: 0.16)

    private func cancelTurn() {
        pending?.cancel()
        pending = nil
        preview = nil
    }

    private var position: Binding<Double> {
        Binding(get: { preview ?? props.progress * props.seconds }, set: { value in
            guard props.seconds > 0 else { return }
            pending?.cancel()
            let target = min(max(value, 0), props.seconds)
            preview = target
            pending = Task { @MainActor in
                do {
                    try await Task.sleep(for: .milliseconds(220))
                    actions.setProgress(target / props.seconds)
                    try await Task.sleep(for: .milliseconds(450))
                    preview = nil
                } catch { return }
            }
        })
    }

    private func key(_ icon: String, _ label: String, _ size: CGFloat, _ glyph: CGFloat,
                     main: Bool = false, active: Bool = false, action: @escaping @MainActor () -> Void) -> some View {
        Button {
            cancelTurn()
            action()
        } label: {
            Image(systemName: icon)
                .font(.system(size: glyph, weight: .semibold))
                .foregroundStyle(main ? Color.black : (active ? amber : Color.white))
                .offset(x: icon == "play.fill" ? 1.5 : 0)
                .frame(width: size, height: size)
                .background {
                    if main {
                        Circle().fill(LinearGradient(
                            colors: [Color(red: 1, green: 0.74, blue: 0.30), amber,
                                     Color(red: 1, green: 0.40, blue: 0.07)],
                            startPoint: .topLeading, endPoint: .bottomTrailing))
                    } else if active {
                        Circle().fill(amber.opacity(0.17))
                    } else if size >= 48 {
                        Circle().fill(Color(white: 0.105))
                    }
                }
                .contentShape(Circle())
        }.buttonStyle(.plain).accessibilityLabel(Text(verbatim: label))
    }

    private var clockText: String {
        guard let p = preview else { return props.elapsed }
        let s = Int(p)
        return String(format: "%d:%02d", s / 60, s % 60)
    }

    var body: some View {
        GeometryReader { area in
            let play: CGFloat = min(64, max(48, min(area.size.height - 116, area.size.width - 108)))
            let gap = max(0, min(12, (area.size.width - play - 96) / 2))
            VStack(spacing: 0) {
                VStack(spacing: 0) {
                    EnjiTitle(text: props.title).id(props.title).frame(height: 23)
                    Text(verbatim: props.artist).font(.system(size: 13, weight: .medium))
                        .foregroundStyle(.secondary).lineLimit(1).frame(height: 17)
                }
                .padding(.horizontal, 9).contentShape(Rectangle()).onTapGesture { titleOpen = true }
                Spacer(minLength: 1)
                HStack(spacing: gap) {
                    key("backward.fill", props.previousLabel, 48, 21, action: actions.previous)
                    if props.buffering {
                        ProgressView().tint(.black)
                            .frame(width: play, height: play)
                            .background(Circle().fill(amber))
                    } else {
                        key(props.playing ? "pause.fill" : "play.fill",
                            props.toggleLabel, play, play * 0.43, main: true, action: actions.toggle)
                    }
                    key("forward.fill", props.nextLabel, 48, 21, action: actions.next)
                }
                HStack(spacing: 6) {
                    Text(verbatim: clockText).foregroundStyle(preview == nil ? Color.white : amber)
                    Text(verbatim: "/").foregroundStyle(.tertiary)
                    Text(verbatim: props.total).foregroundStyle(.secondary)
                }
                .font(.system(size: 14, weight: .semibold, design: .rounded).monospacedDigit())
                .lineLimit(1).minimumScaleFactor(0.8).frame(height: 24)
                Spacer(minLength: 0)
                HStack(spacing: min(15, max(2, (area.size.width - 144) / 2))) {
                    key("shuffle", props.shuffled ? props.repeatAllLabel : props.shuffleLabel,
                        44, 18, active: props.shuffled, action: props.shuffled ? actions.repeatAll : actions.shuffle)
                    key("airplayaudio", props.route, 44, 19) { outputOpen = true }
                    key("music.note.list", props.queueLabel, 44, 19, action: actions.queue)
                }
            }
            .frame(width: area.size.width, height: area.size.height)
        }
        .background(Color.black.ignoresSafeArea())
        .focusable(true).focused($focused)
        .digitalCrownRotation(position, from: 0, through: max(1, props.seconds), by: 1,
                              sensitivity: .low, isContinuous: false, isHapticFeedbackEnabled: true)
        .onAppear { focused = true }
        .onDisappear { cancelTurn() }
        .onChange(of: props.track) { _, _ in cancelTurn() }
        .sheet(isPresented: $outputOpen, onDismiss: { focused = true }) { EnjiOutput(props: props) }
        .sheet(isPresented: $titleOpen, onDismiss: { focused = true }) {
            ScrollView {
                VStack(spacing: 8) {
                    Text(verbatim: props.title).font(.headline)
                    Text(verbatim: props.artist).font(.footnote).foregroundStyle(.secondary)
                }.multilineTextAlignment(.center)
            }
        }
    }
    #else
    var body: some View { Text(verbatim: props.title) }
    #endif
}
