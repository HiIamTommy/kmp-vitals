package dev.vitals.e2e.android

import org.junit.Assert.assertEquals
import org.junit.Test

class GreetingTest {
    @Test
    fun greetingContainsTier() {
        assertEquals("Hello from Vitals E2E (pro)", Greeting.text("pro"))
    }
}
