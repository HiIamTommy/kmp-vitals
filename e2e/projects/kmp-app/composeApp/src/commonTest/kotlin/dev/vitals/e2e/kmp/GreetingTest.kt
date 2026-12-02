package dev.vitals.e2e.kmp

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

class GreetingTest {
    @Test
    fun greetingContainsPlatform() {
        assertEquals("Hello from Vitals E2E (test)", Greeting("test").greet())
    }

    @Test
    fun crasherThrows() {
        assertFailsWith<IllegalStateException> { Crasher.crash() }
    }
}
