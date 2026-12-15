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

    init(now: Date, expiry: Date?, installation: String, defaults: UserDefaults, calendar: Calendar) {
        let key = expiry.map { "expiry-\(Int($0.timeIntervalSince1970))" } ?? installation
        cycle = key
        if defaults.string(forKey: "renewal.cycle") == key,
           let saved = defaults.object(forKey: "renewal.target") as? Date {
            target = saved
        } else {
            let fifthDay = calendar.date(byAdding: .day, value: 5, to: now) ?? now.addingTimeInterval(432000)
            // A delayed first launch must not schedule the alert after expiry.
            target = expiry.map { min(fifthDay, $0.addingTimeInterval(-86400)) } ?? fifthDay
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
import EventKit
import Observation

@MainActor @Observable
private final class RenewalCalendar {
    static let shared = RenewalCalendar()
    private static let title = "Enji 即将过期，请用电脑续签"
    private static let instructions = "请在电脑桌面双击「Enji 手表续签」，完成后在手表上打开一次 Enji，安排下次提醒。"
    private let defaults = UserDefaults.standard
    private let plan: RenewalPlan
    private var requestStore: EKEventStore?
    private var pending = false
    private var attempted = false
    private(set) var message = "正在检查续签提醒"
    private(set) var canRetry = false

    private init() {
        let bundle = Bundle.main
        let profile = bundle.url(forResource: "embedded", withExtension: "mobileprovision")
        let expiry = profile.flatMap { try? Data(contentsOf: $0) }.flatMap { RenewalPlan.expiration(in: $0) }
        let folder = bundle.bundleURL.deletingLastPathComponent().lastPathComponent
        let build = bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""
        plan = RenewalPlan(now: Date(), expiry: expiry, installation: "\(folder)-\(build)",
                           defaults: .standard, calendar: .current)
        if plan.scheduled, let date = defaults.object(forKey: "renewal.date") as? Date {
            showSaved(date)
        }
    }

    private func showSaved(_ date: Date) {
        canRetry = false
        let time = date.formatted(date: .abbreviated, time: .shortened)
        message = date > Date() ? "续签提醒已写入日历\n\(time)" : "续签提醒时间已到\n请在电脑上续签"
    }

    private func failed(_ reason: String) {
        pending = false
        message = reason
        canRetry = true
    }

    func schedule(retry: Bool = false) {
        guard !pending, !plan.scheduled, !attempted || retry else { return }
        guard defaults.string(forKey: "renewal.saved") != plan.cycle else { return }
        attempted = true
        pending = true
        canRetry = false
        guard Bundle.main.object(forInfoDictionaryKey: "NSCalendarsFullAccessUsageDescription") != nil else {
            return failed("安装包缺少日历权限说明")
        }
        switch EKEventStore.authorizationStatus(for: .event) {
        case .fullAccess:
            save()
        case .notDetermined, .writeOnly:
            let store = EKEventStore()
            requestStore = store
            store.requestFullAccessToEvents { [self] granted, _ in
                Task { @MainActor [self] in
                    self.requestStore = nil
                    if granted && EKEventStore.authorizationStatus(for: .event) == .fullAccess {
                        self.save()
                    } else {
                        self.failed("请在系统设置中允许 Enji 完全访问日历，再点重试")
                    }
                }
            }
        default:
            failed("请在系统设置中允许 Enji 完全访问日历，再点重试")
        }
    }

    private func save() {
        let store = EKEventStore()
        let now = Date()
        let date = plan.reminderDate(now: now)
        let event: EKEvent
        // Only move our own still-pending reminder after an early renewal.
        // Never search the user's calendar or edit a renamed or recurring event.
        if let id = defaults.string(forKey: "renewal.event"),
           let previous = store.event(withIdentifier: id),
           previous.title == Self.title, previous.notes == Self.instructions,
           !previous.hasRecurrenceRules, previous.startDate > now,
           previous.calendar.allowsContentModifications {
            event = previous
        } else {
            guard let calendar = store.defaultCalendarForNewEvents, calendar.allowsContentModifications else {
                return failed("没有可写的默认日历，请检查日历同步后重试")
            }
            event = EKEvent(eventStore: store)
            event.calendar = calendar
            event.title = Self.title
            event.notes = Self.instructions
        }
        event.startDate = date
        event.endDate = date.addingTimeInterval(600)
        event.alarms = [EKAlarm(relativeOffset: 0)]
        do {
            try store.save(event, span: .thisEvent, commit: true)
            defaults.set(event.eventIdentifier, forKey: "renewal.event")
            defaults.set(date, forKey: "renewal.date")
            defaults.set(plan.cycle, forKey: "renewal.saved")
            pending = false
            showSaved(date)
        } catch {
            failed("未能写入续签提醒，请检查日历后重试")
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

    var body: some View {
        if props.status {
            let calendar = RenewalCalendar.shared
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: calendar.message).font(.caption).fixedSize(horizontal: false, vertical: true)
                if calendar.canRetry {
                    Button(action: actions.retry) { Text(verbatim: props.retryLabel) }
                }
            }
        } else {
            Color.clear.frame(width: 0, height: 0)
                .allowsHitTesting(false).accessibilityHidden(true)
                .onChange(of: phase, initial: true) { _, phase in
                    if phase == .active { RenewalCalendar.shared.schedule() }
                }
                .onChange(of: props.retryTick) { _, _ in
                    if phase == .active { RenewalCalendar.shared.schedule(retry: true) }
                }
        }
    }
    #else
    var body: some View { EmptyView() }
    #endif
}
#endif
