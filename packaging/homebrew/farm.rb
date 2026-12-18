# Homebrew formula template for farm. Replace every {{PLACEHOLDER}} (see
# packaging/README.md) before use. Builds from source with cargo.
class Farm < Formula
  desc "Keyboard-first dual-pane terminal file manager (Far Manager lineage)"
  homepage "{{HOMEPAGE}}"
  url "{{SOURCE_URL}}"
  sha256 "{{SOURCE_SHA256}}"
  license "{{LICENSE}}"
  head "{{HOMEPAGE}}.git", branch: "master"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args(path: "tui")
    man1.install "doc/farm.1"
    bash_completion.install "doc/completions/farm.bash" => "farm"
    zsh_completion.install "doc/completions/_farm"
    fish_completion.install "doc/completions/farm.fish"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/farm --version")
    assert_match "[ui]", shell_output("#{bin}/farm --print-default-config")
    # farm refuses to start its UI without a terminal (exit status 2).
    assert_match "terminal", shell_output("#{bin}/farm #{testpath} 2>&1", 2)
  end
end
