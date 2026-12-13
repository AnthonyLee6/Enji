import SwiftUI

@main
struct EnjiHost: App {
    var body: some Scene {
        WindowGroup {
            VStack(spacing: 16) {
                Image(systemName: "applewatch").font(.system(size: 54)).foregroundStyle(.orange)
                Text("Enji Music").font(.title.bold())
                Text(Locale.preferredLanguages.first?.hasPrefix("zh") == true
                     ? "请在 Apple Watch 上打开 Enji Music，扫码登录后开始播放。"
                     : "Open Enji Music on Apple Watch and scan the sign-in code to start listening.")
                    .foregroundStyle(.secondary).multilineTextAlignment(.center)
            }.padding(36).preferredColorScheme(.dark)
        }
    }
}
