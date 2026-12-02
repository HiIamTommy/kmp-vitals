package dev.vitals.e2e.kmp

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable

@Composable
fun App(platform: String) {
    MaterialTheme {
        Text(Greeting(platform).greet())
    }
}
