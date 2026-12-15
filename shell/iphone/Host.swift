import SwiftUI
import EventKit
import WatchConnectivity

// Only the reminder timestamp is exchanged. The watch keeps its own
// notification until the phone confirms a successful calendar write.
@MainActor
final class RenewalEvents: NSObject, ObservableObject, WCSessionDelegate {
    private let store = EKEventStore()
    private let defaults = UserDefaults.standard
    private let title = "Enji 即将过期，请用电脑续签"
    private let instructions = "请双击电脑桌面「Enji 手表续签」。完成后在手表打开一次 Enji，安排下次提醒。"
    private var asking = false
    @Published private(set) var status = "等待手表发送续签提醒时间"
    @Published private(set) var retry = false

    func start() {
        guard WCSession.isSupported() else { return }
        let session = WCSession.default
        session.delegate = self
        if session.activationState == .activated {
            receive(session.receivedApplicationContext["enjiRenewal"] as? Int)
        } else {
            session.activate()
        }
    }

    nonisolated func sessionDidBecomeInactive(_ session: WCSession) {}
    nonisolated func sessionDidDeactivate(_ session: WCSession) { session.activate() }
    nonisolated func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
        guard state == .activated else { return }
        let requested = session.receivedApplicationContext["enjiRenewal"] as? Int
        Task { @MainActor in self.receive(requested) }
    }
    nonisolated func session(_ session: WCSession, didReceiveApplicationContext context: [String: Any]) {
        let requested = context["enjiRenewal"] as? Int
        Task { @MainActor in self.receive(requested) }
    }

    private func receive(_ requested: Int?) {
        if let requested, requested > defaults.integer(forKey: "renewal.requested") {
            defaults.set(requested, forKey: "renewal.requested")
        }
        refresh()
    }

    func refresh() {
        guard !asking else { return }
        let stamp = defaults.integer(forKey: "renewal.requested")
        guard stamp > 0 else { return }
        let date = Date(timeIntervalSince1970: Double(stamp))
        guard date > Date() else {
            status = "提醒时间已到，请在电脑上续签"
            retry = false
            return
        }
        if defaults.integer(forKey: "renewal.saved") == stamp {
            acknowledge(stamp, date: date)
            return
        }
        let auth = EKEventStore.authorizationStatus(for: .event)
        let granted: Bool
        if #available(iOS 17, *) { granted = auth == .fullAccess }
        else { granted = auth == .authorized }
        if granted {
            save(stamp, date: date)
        } else if auth == .notDetermined && UIApplication.shared.applicationState == .active {
            asking = true
            let completion: EKEventStoreRequestAccessCompletionHandler = { [weak self] allowed, _ in
                Task { @MainActor [weak self] in
                    guard let self else { return }
                    self.asking = false
                    if allowed { self.refresh() }
                    else { self.needsPermission() }
                }
            }
            if #available(iOS 17, *) { store.requestFullAccessToEvents(completion: completion) }
            else { store.requestAccess(to: .event, completion: completion) }
        } else {
            needsPermission()
        }
    }

    private func needsPermission() {
        status = "请在 iPhone 设置中允许 Enji 完全访问日历，然后重试。"
        retry = true
    }

    private func save(_ stamp: Int, date: Date) {
        let event: EKEvent
        // Only reschedule our own unmodified, still-pending event.
        if let id = defaults.string(forKey: "renewal.event"),
           let old = store.event(withIdentifier: id),
           old.title == title, old.notes == instructions,
           !old.hasRecurrenceRules, !old.hasAttendees, old.startDate > Date(),
           abs(old.startDate.timeIntervalSince1970 - defaults.double(forKey: "renewal.saved")) < 1,
           old.calendar.allowsContentModifications {
            event = old
        } else {
            guard let calendar = store.defaultCalendarForNewEvents, calendar.allowsContentModifications else {
                status = "未找到可写的默认日历，请检查日历同步。"
                retry = true
                return
            }
            event = EKEvent(eventStore: store)
            event.calendar = calendar
            event.title = title
            event.notes = instructions
        }
        event.startDate = date
        event.endDate = date.addingTimeInterval(600)
        event.alarms = [EKAlarm(relativeOffset: 0)]
        do {
            try store.save(event, span: .thisEvent, commit: true)
            defaults.set(event.eventIdentifier, forKey: "renewal.event")
            defaults.set(stamp, forKey: "renewal.saved")
            acknowledge(stamp, date: date)
        } catch {
            store.reset()
            status = "没有写入日历，请检查权限和默认日历后重试。"
            retry = true
        }
    }

    private func acknowledge(_ stamp: Int, date: Date) {
        status = "已写入日历 · " + date.formatted(date: .abbreviated, time: .shortened)
        retry = false
        let session = WCSession.default
        guard session.activationState == .activated,
              session.applicationContext["enjiRenewalSaved"] as? Int != stamp else { return }
        try? session.updateApplicationContext(["enjiRenewalSaved": stamp])
    }
}

@main
struct EnjiHost: App {
    @StateObject private var renewal = RenewalEvents()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 16) {
                Image(systemName: "applewatch").font(.system(size: 54)).foregroundStyle(.orange)
                Text("Enji Music").font(.title.bold())
                Text(Locale.preferredLanguages.first?.hasPrefix("zh") == true
                     ? "请在 Apple Watch 上打开 Enji Music，扫码登录后开始播放。"
                     : "Open Enji Music on Apple Watch and scan the sign-in code to start listening.")
                    .foregroundStyle(.secondary).multilineTextAlignment(.center)
                Label(renewal.status, systemImage: "calendar")
                    .font(.callout).multilineTextAlignment(.center)
                if renewal.retry {
                    Button("重试日历提醒") { renewal.start() }
                        .buttonStyle(.bordered).tint(.orange)
                }
            }.padding(36).preferredColorScheme(.dark)
                .onAppear { renewal.start() }
                .onChange(of: phase) { state in
                    if state == .active { renewal.start() }
                }
        }
    }
}
