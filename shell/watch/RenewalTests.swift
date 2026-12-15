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
        func date(_ day: Int, _ hour: Int = 12) -> Date {
            calendar.date(from: DateComponents(year: 2026, month: 12, day: day, hour: hour))!
        }
        func plan(_ now: Date, _ expiry: Date?, _ install: String = "a") -> RenewalPlan {
            RenewalPlan(now: now, expiry: expiry, installation: install, defaults: defaults, calendar: calendar)
        }
        let profile = try PropertyListSerialization.data(fromPropertyList: ["ExpirationDate": date(8)], format: .xml, options: 0)
        precondition(RenewalPlan.expiration(in: Data([0x30,0xff]) + profile + Data([1,2])) == date(8))
        precondition(RenewalPlan.expiration(in: Data("invalid".utf8)) == nil)
        let first = plan(date(1), date(8))
        precondition(first.target == date(6) && !first.scheduled)
        precondition(plan(date(3), date(8)).target == date(6))
        defaults.set(first.cycle, forKey: "renewal.saved")
        precondition(plan(date(4), date(8), "moved").scheduled)
        let renewed = plan(date(6), date(13))
        precondition(renewed.target == date(11) && !renewed.scheduled)
        precondition(plan(date(9), date(14)).target == date(13))
        precondition(plan(date(10), date(11, 1)).reminderDate(now: date(10)) == date(10).addingTimeInterval(60))
        precondition(plan(date(1), nil).target == date(6))
        precondition(plan(date(5), nil).target == date(6))
        precondition(plan(date(7), nil, "b").target == date(12))
        print("Calendar tests passed")
    }
}
#endif
