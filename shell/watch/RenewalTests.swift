import Foundation

#if os(watchOS)
// Minimal Bern interface for an early SDK typecheck before packaging.
struct BernNativeTheme {}
struct RenewalCalendarNativeProps {
    let status: Bool
    let retryTick: Bool
    let retryLabel: String
}
struct RenewalCalendarNativeActions {
    let retry: @MainActor () -> Void
}
#else
@main
struct RenewalTests {
    static func main() throws {
        let suite = "enji-test-" + UUID().uuidString
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Asia/Shanghai")!
        func date(_ day: Int, _ hour: Int = 12, _ minute: Int = 0) -> Date {
            calendar.date(from: DateComponents(year: 2026, month: 12, day: day, hour: hour, minute: minute))!
        }
        func plan(_ now: Date, _ expiry: Date?, _ install: String = "a") -> RenewalPlan {
            RenewalPlan(now: now, expiry: expiry, installation: install, defaults: defaults, calendar: calendar)
        }
        let profile = try PropertyListSerialization.data(fromPropertyList: ["ExpirationDate": date(8, 12, 54)], format: .xml, options: 0)
        precondition(RenewalPlan.expiration(in: Data([0x30,0xff]) + profile + Data([1,2])) == date(8, 12, 54))
        precondition(RenewalPlan.expiration(in: Data("invalid".utf8)) == nil)
        // Morning / noon expiry (e.g. 12:54) -> previous day 14:00 (22h54m before expiry)
        let first = plan(date(1, 12, 54), date(8, 12, 54))
        precondition(first.target == date(7, 14, 0) && !first.scheduled)
        precondition(plan(date(3, 9, 0), date(8, 12, 54)).target == date(7, 14, 0))
        defaults.set(first.cycle, forKey: "renewal.saved")
        precondition(plan(date(4, 18, 0), date(8, 12, 54), "moved").scheduled)
        // Evening expiry (18:00) -> same day 14:00 (4h before expiry)
        let evening = plan(date(6, 18, 0), date(13, 18, 0))
        precondition(evening.target == date(13, 14, 0) && !evening.scheduled)
        // 14:30 expiry -> previous day 15:00 (23h30m before expiry)
        precondition(plan(date(7, 14, 30), date(14, 14, 30)).target == date(13, 15, 0))
        // 15:30 expiry -> previous day 16:00 (23h30m before expiry)
        precondition(plan(date(8, 15, 30), date(15, 15, 30)).target == date(14, 16, 0))
        // 00:30 expiry -> previous day 14:00 (10h30m before expiry)
        precondition(plan(date(9, 0, 30), date(16, 0, 30)).target == date(15, 14, 0))
        // 16:00 expiry -> same day 14:00 (2h before expiry)
        precondition(plan(date(10, 16, 0), date(17, 16, 0)).target == date(17, 14, 0))
        // Delayed first launch after target already passed -> 1 minute from now
        precondition(plan(date(10, 18, 0), date(11, 1, 0)).reminderDate(now: date(10, 18, 0)) == date(10, 18, 0).addingTimeInterval(60))
        // Missing expiry fallback -> 6th day 14:00
        precondition(plan(date(1, 9, 0), nil, "nil-a").target == date(7, 14, 0))
        precondition(plan(date(5, 9, 0), nil, "nil-a").target == date(7, 14, 0))
        precondition(plan(date(7, 9, 0), nil, "nil-b").target == date(13, 14, 0))
        print("Calendar tests passed")
    }
}
#endif
