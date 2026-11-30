#!/bin/sh
# Vypíše Homebrew formuli pro danou verzi.
# Použití: packaging/render-formula.sh 0.1.0 <složka s *.sha256>
set -eu
version="$1"
dir="$2"
base="https://github.com/HiIamTommy/kmp-vitals/releases/download/v${version}"

sha() {
  cut -d' ' -f1 < "$dir/vitals-$1.tar.gz.sha256"
}

cat <<RUBY
class Vitals < Formula
  desc "Health checks and a simpler ./gradlew for Kotlin Multiplatform projects"
  homepage "https://github.com/HiIamTommy/kmp-vitals"
  version "${version}"
  license "MIT"

  on_macos do
    on_arm do
      url "${base}/vitals-aarch64-apple-darwin.tar.gz"
      sha256 "$(sha aarch64-apple-darwin)"
    end
    on_intel do
      url "${base}/vitals-x86_64-apple-darwin.tar.gz"
      sha256 "$(sha x86_64-apple-darwin)"
    end
  end

  on_linux do
    on_arm do
      url "${base}/vitals-aarch64-unknown-linux-musl.tar.gz"
      sha256 "$(sha aarch64-unknown-linux-musl)"
    end
    on_intel do
      url "${base}/vitals-x86_64-unknown-linux-musl.tar.gz"
      sha256 "$(sha x86_64-unknown-linux-musl)"
    end
  end

  def install
    bin.install "vitals"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/vitals --version")
  end
end
RUBY
