#!/bin/sh
# A stand-in for xcodebuild in core's runner tests (src/build/tests.rs). Its plan is a file beside the kept tree,
# <derived data>/../fake-plan, one line per call: "<exit code> <now|wait|kill|plant:<path>|stat:<path>> <log text>". Each
# call takes the next line, appends its arguments to ../fake-calls, prints DEVELOPER_DIR, the working directory,
# XCODE_XCCONFIG_FILE (the runner never passes it) and the log text, makes the kept tree non-empty as a build
# does and writes its build.db as llbuild does on every build, at its end (an empty one when the test made none; the
# nodes a test put there stay), with "wait" first touches ../fake-started and waits up to 10 s for ../fake-go, with
# "plant:<path>" writes a file at <path> during its run, as a build phase or another session would, copying it
# to ../fake-planted with its times as written, and with
# "stat:<path>" copies <path> to ../fake-stat with its times (cp -p), so a test reads the file's modification time as
# this call saw it. Log text after "|2>|" goes to stderr, where xcodebuild prints "** BUILD FAILED **" and its list of failed
# commands; a task's output, a compiler's crash report too, is on its stdout, with -quiet as without.
dd=""
prev=""
for a in "$@"; do
  [ "$prev" = "-derivedDataPath" ] && dd=$a
  prev=$a
done
dir=$(dirname "$dd")
plan="$dir/fake-plan"
printf '%s\n' "$*" >> "$dir/fake-calls"
line=$(head -n 1 "$plan")
tail -n +2 "$plan" > "$plan.next" && mv "$plan.next" "$plan"
code=${line%% *}
rest=${line#* }
when=${rest%% *}
text=${rest#* }
echo "DEVELOPER_DIR=$DEVELOPER_DIR"
echo "cwd=$(pwd -P)"
echo "XCODE_XCCONFIG_FILE=${XCODE_XCCONFIG_FILE-unset}"
mkdir -p "$dd" && echo built > "$dd/Build.db"
db="$dd/Build/Intermediates.noindex/XCBuildData/build.db"
mkdir -p "$(dirname "$db")"
[ -f "$db" ] || /usr/bin/sqlite3 "$db" "create table key_names (id integer primary key, key string unique);"
case $when in
  plant:*) printf '.env.planted\n' > "${when#plant:}"; cp -p "${when#plant:}" "$dir/fake-planted" ;;
  kill) kill -KILL $$ ;; # as the kernel does when memory runs out
  stat:*) cp -p "${when#stat:}" "$dir/fake-stat" ;;
esac
if [ "$when" = wait ]; then
  : > "$dir/fake-started"
  n=0
  while [ ! -e "$dir/fake-go" ] && [ "$n" -lt 200 ]; do sleep 0.05; n=$((n + 1)); done
  rm -f "$dir/fake-go" "$dir/fake-started"
fi
touch "$db"
out=${text%%"|2>|"*}
printf '%b\n' "$out"
[ "$out" = "$text" ] || printf '%b\n' "${text#*"|2>|"}" >&2
exit "$code"
