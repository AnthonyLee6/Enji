import Foundation

#if os(watchOS) || ENJI_RENEWAL_TEST
// Keep one anchor for the whole signing cycle, even if access is granted later.
struct RenewalPlan {
    let cycle: String
    let target: Date
    let scheduled: Bool

    static func expiration(in data: Data) -> Date? {
        // Provisioning profiles normally contain an XML plist in a CMS envelope.
        // This date is just a scheduling hint. No profile contents are persisted.
        guard let start = data.range(of: Data("<plist".utf8))?.lowerBound,
              let end = data.range(of: Data("</plist>".utf8), in: start..<data.endIndex)?.upperBound,
              let fields = try? PropertyListSerialization.propertyList(
                from: data.subdata(in: start..<end), format: nil
              ) as? [String: Any] else { return nil }
        return fields["ExpirationDate"] as? Date
    }

    /// Pick an afternoon slot (14:00, 15:00 or 16:00 local time) strictly within
    /// the last 24 hours before expiry, leaving at least 2 hours of runway.
    static func afternoonWithin24h(before expiry: Date, calendar: Calendar) -> Date {
        let windowStart = expiry.addingTimeInterval(-86400)
        let latestSafe = expiry.addingTimeInterval(-7200)
        let expiryDay = calendar.startOfDay(for: expiry)
        let prevDay = calendar.date(byAdding: .day, value: -1, to: expiryDay) ?? expiryDay.addingTimeInterval(-86400)
        for (day, hour) in [(expiryDay, 14), (prevDay, 14), (prevDay, 15), (prevDay, 16)] {
            if let candidate = calendar.date(bySettingHour: hour, minute: 0, second: 0, of: day),
               candidate >= windowStart && candidate <= latestSafe {
                return candidate
            }
        }
        return max(windowStart, latestSafe)
    }

    init(now: Date, expiry: Date?, installation: String, defaults: UserDefaults, calendar: Calendar) {
        let key = expiry.map { "v2-expiry-\(Int($0.timeIntervalSince1970))" } ?? "v2-\(installation)"
        cycle = key
        if defaults.string(forKey: "renewal.cycle") == key,
           let saved = defaults.object(forKey: "renewal.target") as? Date {
            target = saved
        } else {
            if let expiry {
                target = RenewalPlan.afternoonWithin24h(before: expiry, calendar: calendar)
            } else {
                let sixthDay = calendar.date(byAdding: .day, value: 6, to: now) ?? now.addingTimeInterval(518400)
                target = calendar.date(bySettingHour: 14, minute: 0, second: 0, of: sixthDay) ?? sixthDay
            }
            defaults.set(target, forKey: "renewal.target")
            defaults.set(key, forKey: "renewal.cycle")
        }
        scheduled = defaults.string(forKey: "renewal.saved") == key
    }

    func reminderDate(now: Date) -> Date {
        max(target, now.addingTimeInterval(60))
    }
}
#endif

#if !ENJI_RENEWAL_TEST
import SwiftUI
#if os(watchOS)
@preconcurrency import UserNotifications
@preconcurrency import WatchConnectivity

// EventKit cannot save events on watchOS. Schedule a local alert even
// without a companion. Only a confirmed calendar save replaces the alert.
@MainActor
private final class RenewalCalendar: NSObject, ObservableObject, WCSessionDelegate {
    static let shared = RenewalCalendar()
    private let defaults = UserDefaults.standard
    private let center = UNUserNotificationCenter.current()
    private let identifier = "enji.renewal"
    private var pending = false
    private var attempted = false
    private var requested: Int = 0
    @Published private(set) var message = "正在检查续签提醒"
    @Published private(set) var canRetry = false

    private lazy var plan: RenewalPlan = {
        let bundle = Bundle.main
        let profile = bundle.url(forResource: "embedded", withExtension: "mobileprovision")
        let expiry = profile.flatMap { try? Data(contentsOf: $0) }.flatMap { RenewalPlan.expiration(in: $0) }
        let folder = bundle.bundleURL.deletingLastPathComponent().lastPathComponent
        let build = bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""
        return RenewalPlan(now: Date(), expiry: expiry, installation: "\(folder)-\(build)",
                           defaults: .standard, calendar: .current)
    }()

    private func showSaved(calendar: Bool) {
        canRetry = false
        let date = Date(timeIntervalSince1970: Double(requested))
        let time = date.formatted(date: .abbreviated, time: .shortened)
        let source = calendar ? "日历" : "手表通知"
        message = date > Date() ? "续签提醒 · \(source)\n\(time)" : "续签提醒时间已到\n请在电脑上续签"
    }

    private func acknowledge(_ date: Int) {
        guard date == requested, date > 0 else { return }
        defaults.set(date, forKey: "renewal.calendar")
        defaults.set(plan.cycle, forKey: "renewal.saved")
        center.removePendingNotificationRequests(withIdentifiers: [identifier])
        showSaved(calendar: true)
    }

    private func sync() {
        let session = WCSession.default
        guard requested > 0, session.activationState == .activated else { return }
        if let date = session.receivedApplicationContext["enjiRenewalSaved"] as? Int, date == requested {
            acknowledge(date)
        } else if session.isCompanionAppInstalled,
                  session.applicationContext["enjiRenewal"] as? Int != requested {
            // Only the reminder time crosses devices. No polling or retries on a timer.
            try? session.updateApplicationContext(["enjiRenewal": requested])
        }
    }

    nonisolated func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
        if state == .activated { Task { @MainActor in self.sync() } }
    }

    nonisolated func session(_ session: WCSession, didReceiveApplicationContext context: [String: Any]) {
        guard let date = context["enjiRenewalSaved"] as? Int else { return }
        Task { @MainActor in self.acknowledge(date) }
    }

    private func addAlert() async throws {
        let content = UNMutableNotificationContent()
        content.title = "Enji 即将过期，请用电脑续签"
        content.body = "双击电脑桌面「Enji 手表续签」，完成后在手表打开一次 Enji。"
        content.sound = .default
        let date = Date(timeIntervalSince1970: Double(requested))
        let trigger = UNTimeIntervalNotificationTrigger(
            timeInterval: max(1, date.timeIntervalSinceNow), repeats: false
        )
        try await center.add(UNNotificationRequest(identifier: identifier, content: content, trigger: trigger))
        if defaults.integer(forKey: "renewal.calendar") == requested {
            acknowledge(requested)
        } else {
            defaults.set(plan.cycle, forKey: "renewal.saved")
            showSaved(calendar: false)
        }
    }

    func refreshStatus() {
        guard !pending, attempted else { return }
        let saved = (plan.scheduled || defaults.string(forKey: "renewal.saved") == plan.cycle)
            && defaults.integer(forKey: "renewal.date") > 0
        if saved { requested = defaults.integer(forKey: "renewal.date") }
        guard requested > 0 else { return }
        let calendarSaved = defaults.integer(forKey: "renewal.calendar") == requested
        if calendarSaved || requested <= Int(Date().timeIntervalSince1970) {
            if saved || calendarSaved { showSaved(calendar: calendarSaved) }
            return
        }
        pending = true
        Task { @MainActor in
            defer { pending = false }
            let settings = await center.notificationSettings()
            if defaults.integer(forKey: "renewal.calendar") == requested { return }
            switch settings.authorizationStatus {
            case .denied:
                message = "请在系统设置中允许 Enji 通知，再点重试"
                canRetry = true
            case .authorized, .provisional:
                let requests = await center.pendingNotificationRequests()
                if defaults.integer(forKey: "renewal.calendar") == requested { return }
                if requests.contains(where: { $0.identifier == identifier }) {
                    defaults.set(plan.cycle, forKey: "renewal.saved")
                    showSaved(calendar: false)
                } else if requested <= Int(Date().timeIntervalSince1970) {
                    showSaved(calendar: false)
                } else {
                    do {
                        try await addAlert()
                    } catch {
                        if defaults.integer(forKey: "renewal.calendar") != requested {
                            message = "未能安排续签通知，请重试"
                            canRetry = true
                        }
                    }
                }
            default:
                break
            }
        }
    }

    func schedule(retry: Bool = false) {
        guard !pending, !attempted || retry else { return }
        attempted = true
        canRetry = false
        let saved = (plan.scheduled || defaults.string(forKey: "renewal.saved") == plan.cycle)
            && defaults.integer(forKey: "renewal.date") > 0
        if saved {
            requested = defaults.integer(forKey: "renewal.date")
        } else {
            requested = Int(plan.reminderDate(now: Date()).timeIntervalSince1970)
            defaults.set(requested, forKey: "renewal.date")
        }
        let calendarSaved = defaults.integer(forKey: "renewal.calendar") == requested
        if saved || calendarSaved { showSaved(calendar: calendarSaved) }
        if calendarSaved || requested <= Int(Date().timeIntervalSince1970) { return }
        if WCSession.isSupported() {
            let session = WCSession.default
            if session.activationState == .activated { sync() }
            else { session.delegate = self; session.activate() }
        }
        pending = true
        Task { @MainActor in
            defer { pending = false }
            do {
                // Preferences survive an overwrite. They cannot prove that the
                // system still has our alert or that permission is still granted.
                if saved {
                    let settings = await center.notificationSettings()
                    if defaults.integer(forKey: "renewal.calendar") == requested { return }
                    if settings.authorizationStatus == .denied {
                        message = "请在系统设置中允许 Enji 通知，再点重试"
                        canRetry = true
                        return
                    }
                    let requests = await center.pendingNotificationRequests()
                    if defaults.integer(forKey: "renewal.calendar") == requested { return }
                    if requests.contains(where: { $0.identifier == identifier }) { return }
                    if requested <= Int(Date().timeIntervalSince1970) {
                        showSaved(calendar: false)
                        return
                    }
                }
                if defaults.integer(forKey: "renewal.calendar") == requested { return }
                guard try await center.requestAuthorization(options: [.alert, .sound]) else {
                    if defaults.integer(forKey: "renewal.calendar") != requested {
                        message = "请在系统设置中允许 Enji 通知，再点重试"
                        canRetry = true
                    }
                    return
                }
                if defaults.integer(forKey: "renewal.calendar") == requested { return }
                try await addAlert()
            } catch {
                if defaults.integer(forKey: "renewal.calendar") != requested {
                    message = "未能安排续签通知，请重试"
                    canRetry = true
                }
            }
        }
    }
}
#endif

struct RenewalCalendarNativeView: View {
    let props: RenewalCalendarNativeProps
    let actions: RenewalCalendarNativeActions
    let theme: BernNativeTheme
    #if os(watchOS)
    @Environment(\.scenePhase) private var phase
    @ObservedObject private var calendar = RenewalCalendar.shared

    var body: some View {
        if props.status {
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: calendar.message).font(.caption).fixedSize(horizontal: false, vertical: true)
                if calendar.canRetry {
                    Button(action: actions.retry) { Text(verbatim: props.retryLabel) }
                }
            }
            .onAppear { calendar.refreshStatus() }
            .onChange(of: phase) { _, value in
                if value == .active { calendar.refreshStatus() }
            }
        } else {
            Color.clear.frame(width: 0, height: 0)
                .allowsHitTesting(false).accessibilityHidden(true)
                .onChange(of: phase, initial: true) { _, phase in
                    if phase == .active { calendar.schedule() }
                }
                .onChange(of: props.retryTick) { _, _ in
                    if phase == .active { calendar.schedule(retry: true) }
                }
        }
    }
    #else
    var body: some View { EmptyView() }
    #endif
}
#endif
