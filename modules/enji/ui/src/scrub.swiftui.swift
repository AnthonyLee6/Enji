// The watch's playback scrubber: turning the Digital Crown moves the song,
// with a click per notch. The engine keeps `progress` (0...1) current; a
// turn calls back `setProgress`, which the worker debounces before seeking.
import SwiftUI

struct WatchScrubNativeView: View {
    let props: WatchScrubNativeProps
    let actions: WatchScrubNativeActions
    let theme: BernNativeTheme

    #if os(watchOS)
    @State private var crown: Double = 0
    @State private var dragging = false
    #endif

    var body: some View {
        #if os(watchOS)
        Text(verbatim: props.readout)
            .font(.system(size: 12, weight: .semibold).monospacedDigit())
            .foregroundStyle(theme.textSecondary)
            .focusable(true)
            .digitalCrownRotation(
                Binding(
                    get: { dragging ? crown : props.progress * props.progressMax },
                    set: { value in
                        crown = min(max(value, props.progressMin), props.progressMax)
                        dragging = true
                        if props.progressMax > 0 {
                            actions.setProgress(crown / props.progressMax)
                        }
                    }
                ),
                from: props.progressMin,
                through: props.progressMax,
                sensitivity: .medium,
                isHapticFeedbackEnabled: true
            )
            .onChange(of: props.progress) { _ in
                // The engine moved the song (next track, auto advance): the
                // crown follows the song again instead of holding its turn.
                dragging = false
            }
        #else
        Text(verbatim: props.readout)
            .font(.caption.monospacedDigit())
            .foregroundStyle(theme.textSecondary)
        #endif
    }
}
