package dev.vitals.e2e.android

import android.app.Activity
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.widget.TextView

/**
 * Aplikace pro e2e testy Vitals.
 *
 * - Po startu každou sekundu zaloguje `VITALS_E2E_TICK` (test `vitals logs android`).
 * - S extra `crash=true` spadne s `VITALS_E2E_CRASH` (test `vitals crash android`).
 */
class MainActivity : Activity() {
    private val handler = Handler(Looper.getMainLooper())
    private var tick = 0

    private val ticker = object : Runnable {
        override fun run() {
            Log.i(TAG, "VITALS_E2E_TICK ${tick++}")
            handler.postDelayed(this, 1000)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val tier = if (packageName.endsWith(".pro")) "pro" else "free"
        setContentView(TextView(this).apply { text = Greeting.text(tier) })
        Log.i(TAG, "VITALS_E2E_STARTED $tier")
        if (intent.getBooleanExtra("crash", false)) {
            Crasher.crash()
        }
    }

    override fun onResume() {
        super.onResume()
        handler.post(ticker)
    }

    override fun onPause() {
        handler.removeCallbacks(ticker)
        super.onPause()
    }

    companion object {
        const val TAG = "VitalsE2E"
    }
}

object Crasher {
    fun crash(): Nothing = throw IllegalStateException("VITALS_E2E_CRASH requested by test")
}
