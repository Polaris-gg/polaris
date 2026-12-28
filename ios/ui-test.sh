#!/bin/bash
# Builds the app and tests it in the simulator. The computer it is paired with is a stand-in
# (rust/polaris-link/examples/host.rs): no real agent runs. Pictures of the app land in
# build/pictures. Run build-link.sh first.
set -euo pipefail
cd "$(dirname "$0")"
rm -rf build/results build/pictures build/computer build/orders build/host.log
mkdir -p build/results

xcode() { xcodebuild -project Polaris.xcodeproj -scheme Polaris -derivedDataPath build/derived "$@"; }

# The newest simulator of a kind that this Xcode can use. A machine that was just started may list
# none at first, so it is asked again.
simulator() {
    for _ in 1 2 3 4 5 6 7 8; do
        xcode -showdestinations > build/destinations.txt 2>&1 || true
        python3 -c '
import re, sys
found = []
for line in open(sys.argv[2]):
    about = dict(re.findall(r"(\w+):([^,}]+?)\s*(?:,|\})", line))
    if about.get("platform") == "iOS Simulator" and about.get("name", "").startswith(sys.argv[1]) and "OS" in about and "error" not in about:
        found.append(([-int(n) for n in about["OS"].split(".")], about["name"], about["id"]))
if not found:
    sys.exit(1)
print(min(found)[2])' "$1" build/destinations.txt && return
        sleep 15
    done
    echo "no simulator called $1:" >&2
    cat build/destinations.txt >&2
    xcrun simctl list devices available >&2
    return 1
}
xcrun simctl list devices available > /dev/null || true
phone=$(simulator iPhone)
tablet=$(simulator "iPad Pro")
echo "simulators: $phone $tablet"

xcode build-for-testing -destination "id=$phone" -quiet
(cd ../rust && cargo build -p polaris-link --example host --locked)

# One simulator at a time: two are too much for a small machine.
boot() {
    xcrun simctl boot "$1" || true
    xcrun simctl bootstatus "$1" -b > /dev/null
    # A new simulator explains its keyboard first, and swallows what is typed meanwhile.
    xcrun simctl spawn "$1" defaults write com.apple.keyboard.preferences DidShowContinuousPathIntroduction -bool true
}
# A test that hangs is ended, so that there are results to look at.
check() {
    xcode test-without-building -destination "id=$1" -test-timeouts-enabled YES -default-test-execution-time-allowance 480 -maximum-test-execution-time-allowance 600 "${@:2}"
}

mkfifo build/orders
../rust/target/debug/examples/host build/computer < build/orders > build/host.log &
computer=$!
exec 3> build/orders
trap 'kill $computer 2>/dev/null || true' EXIT
echo pair >&3
until link=$(grep -o -m1 'polaris://[^ ]*' build/host.log); do
    kill -0 $computer || { cat build/host.log; exit 1; }
    sleep 0.2
done
# Somebody at the computer, who allows the one that asks.
(while kill -0 $computer 2>/dev/null; do
    if grep -q "wants to connect" build/host.log; then echo "allow full" >&3; break; fi
    sleep 0.2
done) &

failed=0
boot "$phone"
TEST_RUNNER_POLARIS_LINK="$link" check "$phone" -resultBundlePath build/results/phone.xcresult || failed=1
xcrun simctl shutdown "$phone" || true
boot "$tablet"
check "$tablet" -only-testing:PolarisUITests/PictureTests -resultBundlePath build/results/tablet.xcresult || failed=1

for device in phone tablet; do
    out=build/pictures/$device
    mkdir -p $out
    xcrun xcresulttool export attachments --path build/results/$device.xcresult --output-path $out || continue
    python3 - $out <<'PY'
import json, os, sys
out = sys.argv[1]
with open(os.path.join(out, "manifest.json")) as f:
    tests = json.load(f)
for attachment in (a for t in tests for a in t["attachments"]):
    # "list_0_<uuid>.png" becomes "list.png". What a failed test left besides is in the results.
    name = attachment["suggestedHumanReadableName"]
    file = os.path.join(out, attachment["exportedFileName"])
    if name.endswith(".png"):
        os.replace(file, os.path.join(out, name.rsplit("_", 2)[0].replace('"', "") + ".png"))
    else:
        os.remove(file)
os.remove(os.path.join(out, "manifest.json"))
PY
done
exit $failed
