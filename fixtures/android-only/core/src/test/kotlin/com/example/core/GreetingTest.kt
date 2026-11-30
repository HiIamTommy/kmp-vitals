package com.example.core

import org.junit.Assert.assertEquals
import org.junit.Test

class GreetingTest {
    @Test
    fun greets() = assertEquals("Hello, Android!", Greeting().greet())
}
