package dev.vitals.e2e.kmp

import androidx.compose.ui.window.ComposeUIViewController

fun MainViewController() = ComposeUIViewController { App("iOS") }

/** Volá Swift při spuštění s `--crash`: nezachycená Kotlin výjimka ukončí aplikaci. */
fun crashFromKotlin() {
    Crasher.crash()
}
