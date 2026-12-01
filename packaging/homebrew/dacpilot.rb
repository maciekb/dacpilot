cask "dacpilot" do
  arch arm: "aarch64", intel: "x64"

  version "0.1.0"
  sha256 arm:   :no_check,
         intel: :no_check

  url "https://github.com/maciekb/dacpilot/releases/download/v#{version}/DacPilot_#{version}_#{arch}.dmg"
  name "DacPilot"
  desc "Cross-platform monitor, controller, and 10-band PEQ editor for USB/Bluetooth DAC/AMPs"
  homepage "https://github.com/maciekb/dacpilot"

  app "DacPilot.app"

  zap trash: [
    "~/Library/Application Support/dev.dacpilot.app",
    "~/Library/Caches/dev.dacpilot.app",
    "~/Library/Preferences/dev.dacpilot.app.plist",
  ]
end
