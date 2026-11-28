import SwiftUI
import Shared

struct ContentView: View {
    var body: some View { Text(Greeting().greet()) }
}

struct DetailView: View {
    var body: some View { Text("Detail") }
}
