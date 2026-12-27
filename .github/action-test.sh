# Runs the script of the GitHub Action the way GitHub does, on small repositories, for the
# events and checkouts that people have. Needs git and cargo: `bash .github/action-test.sh`
set -eo pipefail

GITHUB_ACTION_PATH=$(cd "$(dirname "$0")/.." && pwd)
RUNNER_TEMP=${RUNNER_TEMP:-$(mktemp -d)}
GITHUB_STEP_SUMMARY=$RUNNER_TEMP/action-test-summary.md
export GITHUB_ACTION_PATH RUNNER_TEMP GITHUB_STEP_SUMMARY
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.autocrlf GIT_CONFIG_VALUE_0=false
place=$(mktemp -d)
cd "$place"

# Runs the action in a folder. The rest are variables, on top of an empty event.
act() {
  local folder=$1 status=0
  shift
  : > "$GITHUB_STEP_SUMMARY"
  text=$(cd "$folder" && env COMMAND=audit ARGS= ANNOTATIONS=true BASE= PULL_BASE= PULL_HEAD= QUEUE_BASE= \
    BEFORE= MAIN_BRANCH=main GITHUB_REF_TYPE=branch "$@" \
    "$BASH" --noprofile --norc -eo pipefail -c 'source "$GITHUB_ACTION_PATH/.github/action.sh"' 2>&1) || status=$?
  text="$text
exit $status"
}
# What the last run has to say, and with `not` what it must not say.
expect() {
  local name=$1 part wanted=yes found
  shift
  for part in "$@"; do
    if [ "$part" = not ]; then wanted=no; continue; fi
    found=no
    if grep -qF -- "$part" <<< "$text"; then found=yes; fi
    if [ "$found" != "$wanted" ]; then
      printf 'FAILED: %s\n`%s` found: %s\n%s\n' "$name" "$part" "$found" "$text"
      exit 1
    fi
  done
  echo "ok  $name"
}
commit() { git add -A && git commit -qm "$1" && git rev-parse HEAD; }
# A checkout with one commit, as actions/checkout makes it.
shallow() {
  rm -rf "$2" && git init -q "$2"
  git -C "$2" remote add origin ../origin
  git -C "$2" fetch -q --depth=1 origin "+$1:refs/remotes/$1"
  git -C "$2" checkout -q --detach "refs/remotes/$1"
}

git init -q --bare origin && git init -q work && cd work
git symbolic-ref HEAD refs/heads/main
git remote add origin ../origin
git -C ../origin symbolic-ref HEAD refs/heads/main
cargo init -q --lib --name demo --vcs none
printf '/target\nCargo.lock\n' > .gitignore
start=$(commit start)
# A pull request with a shortcut, and an honest one from the same day.
git checkout -qb shortcut
echo 'pub fn first(v: &[u32]) -> u32 { *v.first().unwrap() }' > src/first.rs
commit shortcut > /dev/null
echo '// more' >> src/first.rs
shortcut=$(commit more)
git checkout -qb honest "$start"
echo '// honest' >> src/lib.rs
honest=$(commit honest)
# Since then, somebody else changed the main branch.
git checkout -q main
echo 'pub fn last(v: &[u32]) -> u32 { *v.last().unwrap() }' > src/last.rs
main=$(commit other)
for branch in shortcut honest; do
  git checkout -q --detach main
  git merge -q --no-ff "$branch" -m "Merge $branch into main"
  git push -q origin "HEAD:refs/pull/$branch/merge"
done
git push -q origin main shortcut honest
cd ..

git clone -q origin all
git -C all fetch -q origin '+refs/pull/*:refs/remotes/pull/*'
all() { git -C all checkout -q --detach "$1"; }

all pull/shortcut/merge
act all PULL_BASE="$start" PULL_HEAD="$shortcut"
expect "a pull request with a shortcut" "first.rs,line=1" "exit 1" not "last.rs"
grep -q 'first.rs:1  unwrap' "$GITHUB_STEP_SUMMARY"
all pull/honest/merge
act all PULL_BASE="$start" PULL_HEAD="$honest"
expect "work of others is not judged when the main branch moved on" "1 changed file" "exit 0"
for branch in shortcut honest; do
  shallow "pull/$branch/merge" few
  act few PULL_BASE="$start" PULL_HEAD="${!branch}"
  expect "pull request $branch, checked out with one commit" "1 changed file" not "last.rs"
done
act few BASE=main
expect "a base that is the name of a branch" "compared with origin/main"
act few BASE=nowhere
expect "a base that does not exist" "\`nowhere\` is not in this checkout" "exit 3"
grep -q nowhere "$GITHUB_STEP_SUMMARY"
all origin/shortcut
act all PULL_BASE="$main" PULL_HEAD="$shortcut"
expect "a checkout of the pull request alone" "first.rs:1" "exit 1" not "last.rs"
act all QUEUE_BASE="$start"
expect "a merge queue" "first.rs:1" "exit 1"

act all BEFORE="$shortcut~1"
expect "a push of one more commit" "0 shortcuts" "exit 0"
act all BEFORE=0000000000000000000000000000000000000000
expect "the first push of a branch" "first.rs:1" "exit 1" not "last.rs"
act all BEFORE=1234567890123456789012345678901234567890
expect "a force push, the old commit is gone" "first.rs:1" "exit 1" not "last.rs"
act all BEFORE="$honest"
expect "a force push, the old commit is still there" "first.rs:1" "exit 1" not "last.rs"
act all BEFORE=0000000000000000000000000000000000000000 GITHUB_REF_TYPE=tag
expect "a tag" "0 changed files" "exit 0"
shallow heads/shortcut few
act few BEFORE="$shortcut~1"
expect "a push, checked out with one commit" "1 changed file" "exit 0"
act all
expect "a schedule or a start by hand" "0 changed files" "exit 0"

mkdir -p all/.cargo
printf '[build]\ntarget = "thumbv7em-none-eabihf"\nrustflags = ["--nonsense"]\n' > all/.cargo/config.toml
rm -rf "$RUNNER_TEMP/rustsure"
act all RUSTFLAGS=--nonsense CARGO_BUILD_TARGET=nonsense
expect "a project with its own target and flags" "1 changed file" "0 shortcuts" "exit 0"
rm -r all/.cargo
printf '[toolchain]\nchannel = "1.60.0"\n' > all/rust-toolchain.toml
rm -rf "$RUNNER_TEMP/rustsure"
act all RUSTUP_AUTO_INSTALL=0
expect "a project that names an old toolchain, which is not here" "0 shortcuts" "exit 0" not "1.60.0"
rm all/rust-toolchain.toml
act all BASE="$start" GIT_TEST_ASSUME_DIFFERENT_OWNER=1
expect "a container, where the files belong to somebody else" "first.rs:1" "exit 1"

mkdir "a b" && mv all "a b/all"
act . BASE=main ARGS=$'--dir "a b/all"\n--allow-fewer-tests -- --all-features'
expect "options with quotes, on two lines, for a project in a folder" "compared with main" "exit 1"
act . ARGS="--dir '$place/a b/all' --nonsense"
expect "every option counts" "unknown option \`--nonsense\`" "exit 3"
grep -q nonsense "$GITHUB_STEP_SUMMARY"

cd / && rm -rf "$place"
