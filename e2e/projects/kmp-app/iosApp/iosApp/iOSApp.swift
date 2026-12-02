import ComposeApp
import os
import SwiftUI
import UIKit

/// iOS aplikace KMP projektu pro e2e testy Vitals.
///
/// - Každou sekundu zaloguje `VITALS_E2E_TICK` (os_log) a `VITALS_E2E_PRINT` (print).
/// - S argumentem `--crash` spadne v Kotlinu (rámce z frameworku ComposeApp).
@main
struct iOSApp: App {
    private let ticker = Ticker()

    init() {
        if CommandLine.arguments.contains("--crash") {
            MainViewControllerKt.crashFromKotlin()
        }
        ticker.start()
    }

    var body: some Scene {
        WindowGroup {
            ComposeView().ignoresSafeArea()
        }
    }
}

struct ComposeView: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> UIViewController {
        MainViewControllerKt.MainViewController()
    }

    func updateUIViewController(_ uiViewController: UIViewController, context: Context) {}
}

final class Ticker {
    private let logger = Logger(subsystem: Bundle.main.bundleIdentifier ?? "dev.vitals.e2e.kmp.ios", category: "e2e")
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
