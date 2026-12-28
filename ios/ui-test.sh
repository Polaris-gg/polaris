#!/bin/bash
# Builds the app and tests it in the simulator. The computer it is paired with is a stand-in
# (rust/polaris-link/examples/host.rs): no real agent runs. Pictures of the app land in
# build/pictures. Run build-link.sh first.
set -euo pipefail
cd "$(dirname "$0")"
rm -rf build/results build/pictures build/computer build/orders build/host.log
mkdir -p build

xcode() { xcodebuild -project Polaris.xcodeproj -scheme Polaris -derivedDataPath build/derived "$@"; }

# The newest simulator of a kind that this Xcode can use.
simulator() {
    xcode -showdestinations 2>/dev/null | python3 -c '
import re, sys
found = []
for line in sys.stdin:
    about = dict(re.findall(r"(\w+):([^,}]+?)\s*(?:,|\})", line))
    if about.get("platform") == "iOS Simulator" and about.get("name", "").startswith(sys.argv[1]) and "OS" in about:
        found.append(([-int(n) for n in about["OS"].split(".")], about["name"], about["id"]))
print(min(found)[2])' "$1"
}
phone=$(simulator iPhone)
tablet=$(simulator "iPad Pro")
echo "simulators: $phone $tablet"

xcode build-for-testing -destination "id=$phone" -quiet
(cd ../rust && cargo build -p polaris-link --example host --locked)
for device in "$phone" "$tablet"; do
    xcrun simctl boot "$device" || true
    xcrun simctl bootstatus "$device" -b
done

mkfifo build/orders
../rust/target/debug/examples/host build/computer < build/orders > build/host.log &
computer=$!
exec 3> build/orders
trap 'kill $computer 2>/dev/null || true' EXIT
echo pair >&3
until link=$(grep -o -m1 'polaris://[^ ]*' build/host.log); do sleep 0.2; done
# Somebody at the computer, who allows whoever asks.
(tail -n +1 -F build/host.log 2>/dev/null | while read -r line; do
    case "$line" in *"wants to connect"*) echo "allow full" >&3 ;; esac
done) &

failed=0
TEST_RUNNER_POLARIS_LINK="$link" xcode test-without-building -destination "id=$phone" -resultBundlePath build/results/phone.xcresult || failed=1
xcode test-without-building -destination "id=$tablet" -only-testing:PolarisUITests/PictureTests -resultBundlePath build/results/tablet.xcresult || failed=1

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
    # "list_0_<uuid>.png" becomes "list.png".
    name = attachment["suggestedHumanReadableName"]
    end = os.path.splitext(name)[1]
    os.replace(os.path.join(out, attachment["exportedFileName"]), os.path.join(out, name.rsplit("_", 2)[0] + end))
os.remove(os.path.join(out, "manifest.json"))
PY
done
exit $failed
