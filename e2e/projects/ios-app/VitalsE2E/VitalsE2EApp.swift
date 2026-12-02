import os
import SwiftUI

/// Aplikace pro e2e testy Vitals.
///
/// - Každou sekundu zaloguje `VITALS_E2E_TICK` přes os_log a `VITALS_E2E_PRINT` přes print
///   (testy `vitals logs ios` a `vitals logs ios --console`).
/// - S argumentem `--crash` spadne (test `vitals crash ios`).
@main
struct VitalsE2EApp: App {
    private let ticker = Ticker()

    init() {
        if CommandLine.arguments.contains("--crash") {
            Crasher.crash()
        }
        ticker.start()
    }

    var body: some Scene {
        WindowGroup {
            Text(Greeting.text(platform: "iOS"))
        }
    }
}

enum Greeting {
    static func text(platform: String) -> String {
        "Hello from Vitals E2E (\(platform))"
    }
}

enum Crasher {
    static func crash() -> Never {
        fatalError("VITALS_E2E_CRASH requested by test")
    }
}

final class Ticker {
    private let logger = Logger(subsystem: Bundle.main.bundleIdentifier ?? "dev.vitals.e2e.ios", category: "e2e")
    private var timer: Timer?
    private var count = 0

    func start() {
        logger.notice("VITALS_E2E_STARTED")
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            guard let self else { return }
            self.logger.notice("VITALS_E2E_TICK \(self.count, privacy: .public)")
            print("VITALS_E2E_PRINT \(self.count)")
            self.count += 1
        }
    }
}
