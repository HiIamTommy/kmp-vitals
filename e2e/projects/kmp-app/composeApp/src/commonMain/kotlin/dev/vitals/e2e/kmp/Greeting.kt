package dev.vitals.e2e.kmp

class Greeting(private val platform: String) {
    fun greet(): String = "Hello from Vitals E2E ($platform)"
}

/** Sdílený kód, který spadne. Testuje, že `vitals crash` najde rámce z vlastního kódu. */
object Crasher {
    fun crash(): Nothing = throw IllegalStateException("VITALS_E2E_CRASH requested by test")
}
