import SwiftUI
#if os(watchOS)
import AVFAudio
import Combine
import WatchKit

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

// The local origin adjusts long-form audio on this watch, including AirPods.
// WatchKit handles the volume steps. The time row provides compact feedback.
private struct EnjiCrownVolume: WKInterfaceObjectRepresentable {
    let active: Bool

    final class Coordinator {
        var active = false
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeWKInterfaceObject(context: Context) -> WKInterfaceVolumeControl {
        WKInterfaceVolumeControl(origin: .local)
    }

    func updateWKInterfaceObject(_ control: WKInterfaceVolumeControl, context: Context) {
        let state = context.coordinator
        guard state.active != active else { return }
        state.active = active
        if active {
            DispatchQueue.main.async { [weak control, weak state] in
                if state?.active == true { control?.focus() }
            }
        } else {
            control.resignFocus()
        }
    }

    static func dismantleWKInterfaceObject(_ control: WKInterfaceVolumeControl, coordinator: Coordinator) {
        coordinator.active = false
        control.resignFocus()
    }
}

private struct EnjiVolumeFeedback: View {
    @State private var level: Int?

    var body: some View {
        Color.clear
            .overlay {
                if let level {
                    HStack(spacing: 4) {
                        Image(systemName: level == 0 ? "speaker.slash.fill" : "speaker.wave.2.fill")
                        Text(Double(level) / 100, format: .percent)
                    }
                    .foregroundStyle(.orange)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Color.black)
                }
            }
            .onReceive(AVAudioSession.sharedInstance().publisher(for: \.outputVolume, options: [.new])
                .receive(on: RunLoop.main)) { volume in
                guard (0...1).contains(volume) else { return }
                level = Int((volume * 100).rounded())
            }
            .task(id: level) {
                guard level != nil else { return }
                do {
                    try await Task.sleep(for: .milliseconds(1100))
                    level = nil
                } catch {}
            }
    }
}
#endif

struct WatchScrubNativeView: View {
    let props: WatchScrubNativeProps
    let actions: WatchScrubNativeActions
    let theme: BernNativeTheme

    #if os(watchOS)
    @Environment(\.scenePhase) private var phase
    @Environment(\.isLuminanceReduced) private var dim
    @FocusState private var focused: Bool
    @State private var visible = false
    @State private var scrubbing = false
    @State private var titleOpen = false
    @State private var preview: Double?
    private let amber = Color(red: 1, green: 0.56, blue: 0.16)

    private var showTime: Bool {
        visible && phase == .active && !dim && !titleOpen
    }

    private func endScrub() {
        scrubbing = false
        preview = nil
    }

    private var position: Binding<Double> {
        Binding(get: { preview ?? props.progress * props.seconds }, set: { value in
            guard scrubbing, props.seconds > 0, !props.buffering else { return }
            preview = min(max(value, 0), props.seconds)
        })
    }

    private func key(_ icon: String, _ label: String, _ size: CGFloat, _ glyph: CGFloat,
                     main: Bool = false, active: Bool = false, action: @escaping @MainActor () -> Void) -> some View {
        Button {
            if scrubbing { endScrub() }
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

    private var timeRow: some View {
        HStack(spacing: 6) {
            Text(verbatim: clockText).foregroundStyle(scrubbing ? amber : Color.white)
            Text(verbatim: "/").foregroundStyle(.tertiary)
            Text(verbatim: props.total).foregroundStyle(.secondary)
        }
        .lineLimit(1).minimumScaleFactor(0.8)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color.black)
    }

    // Only one control owns the Crown. Tapping the clock hands it to seek
    // temporarily. Dismissing the sheet or raising the wrist restores volume.
    private var clock: some View {
        ZStack {
            if scrubbing {
                timeRow.focusable().focused($focused)
                    .digitalCrownRotation(position, from: 0, through: max(1, props.seconds), by: 1,
                                          sensitivity: .low, isContinuous: false, isHapticFeedbackEnabled: true)
                    .onAppear { focused = true }
                    .task(id: preview) {
                        do {
                            if let target = preview, props.seconds > 0 {
                                try await Task.sleep(for: .milliseconds(220))
                                actions.setProgress(target / props.seconds)
                                try await Task.sleep(for: .milliseconds(1200))
                            } else {
                                try await Task.sleep(for: .seconds(3))
                            }
                            endScrub()
                        } catch {}
                    }
            } else {
                if visible && !titleOpen {
                    EnjiCrownVolume(active: showTime)
                }
                timeRow
                if showTime { EnjiVolumeFeedback() }
            }
        }
        .font(.system(size: 14, weight: .semibold, design: .rounded).monospacedDigit())
        .frame(height: 26).clipped().contentShape(Rectangle())
        .onTapGesture {
            guard props.seconds > 0, !props.buffering else { return }
            if scrubbing { endScrub() } else { scrubbing = true }
        }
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
                .padding(.horizontal, 9).contentShape(Rectangle()).onTapGesture {
                    endScrub()
                    titleOpen = true
                }
                Spacer(minLength: 1)
                HStack(spacing: gap) {
                    key("backward.fill", props.previousLabel, 48, 21, action: actions.previous)
                    if props.buffering {
                        Button(action: actions.toggle) {
                            ProgressView().tint(.black)
                                .frame(width: play, height: play)
                                .background(Circle().fill(amber))
                                .contentShape(Circle())
                        }
                        .buttonStyle(.plain).accessibilityLabel(Text(verbatim: props.cancelLoading))
                    } else {
                        key(props.playing ? "pause.fill" : "play.fill",
                            props.toggleLabel, play, play * 0.43, main: true, action: actions.toggle)
                    }
                    key("forward.fill", props.nextLabel, 48, 21, action: actions.next)
                }
                clock
                Spacer(minLength: 0)
                HStack(spacing: min(15, max(2, (area.size.width - 144) / 2))) {
                    key("shuffle", props.shuffled ? props.repeatAllLabel : props.shuffleLabel,
                        44, 18, active: props.shuffled, action: props.shuffled ? actions.repeatAll : actions.shuffle)
                    key(props.liked ? "heart.fill" : "heart", props.liked ? props.unlike : props.likeLabel,
                        44, 19, active: props.liked, action: actions.like)
                        .disabled(props.track <= 0)
                    key("music.note.list", props.queueLabel, 44, 19, action: actions.queue)
                }
            }
            .frame(width: area.size.width, height: area.size.height)
        }
        .background(Color.black.ignoresSafeArea())
        .onAppear { visible = true }
        .onDisappear {
            visible = false
            actions.hideClock()
            endScrub()
        }
        .onChange(of: showTime) { _, showing in
            if showing { actions.showClock() } else { actions.hideClock() }
        }
        .onChange(of: phase) { _, value in if value != .active { endScrub() } }
        .onChange(of: props.track) { _, _ in endScrub() }
        .onChange(of: props.buffering) { _, busy in if busy { endScrub() } }
        .sheet(isPresented: $titleOpen) {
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
