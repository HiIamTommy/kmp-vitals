import SwiftUI
import Collections

struct ContentView: View {
    @State private var notes: Deque<String> = ["Hello"]

    var body: some View {
        List(Array(notes), id: \.self) { Text($0) }
    }
}
