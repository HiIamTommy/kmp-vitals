package dev.vitals.e2e.kmp

import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application

fun main() = application {
    Window(onCloseRequest = ::exitApplication, title = "Vitals E2E") {
        App("Desktop")
    }
}
