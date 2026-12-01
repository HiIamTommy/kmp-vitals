package dev.vitals.e2e.kmp

import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.LaunchedEffect
import kotlinx.coroutines.delay

/**
 * Každou sekundu zaloguje `VITALS_E2E_TICK`, s extra `crash=true` spadne ve sdíleném kódu.
 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Log.i(TAG, "VITALS_E2E_STARTED")
        if (intent.getBooleanExtra("crash", false)) {
            Crasher.crash()
        }
        setContent {
            LaunchedEffect(Unit) {
                var tick = 0
                while (true) {
                    Log.i(TAG, "VITALS_E2E_TICK ${tick++}")
                    delay(1000)
                }
            }
            App("Android")
        }
    }

    companion object {
        const val TAG = "VitalsE2E"
    }
}
