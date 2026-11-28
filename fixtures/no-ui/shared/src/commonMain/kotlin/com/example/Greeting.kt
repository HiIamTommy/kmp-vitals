package com.example

import java.time.LocalDate
import kotlinx.coroutines.flow.Flow

class Greeting {
    fun greet(): String = "Hello, today is ${LocalDate.now()}"
}
