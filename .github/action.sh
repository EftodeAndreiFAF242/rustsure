# What the GitHub Action does; action.yml runs it. `action-test.sh` tries it out.
# It has to work in the bash 3.2 of macOS.
set -eo pipefail

# The tool is built in its own folder. Otherwise the project would decide how: with an
# old toolchain, for a microcontroller, or with every warning as an error.
build() (
  cd "$GITHUB_ACTION_PATH/skills/rustsure/tool" &&
    env -u RUSTFLAGS -u CARGO_ENCODED_RUSTFLAGS -u CARGO_BUILD_RUSTFLAGS -u CARGO_BUILD_TARGET \
      cargo "$@" --quiet --release --locked --target-dir "$RUNNER_TEMP/rustsure"
)
build build || build +stable build
tool="$RUNNER_TEMP/rustsure/release/rustsure"

# The audit only reads. Without this, rustup would first download the toolchain that the
# project names in rust-toolchain.toml. The full check needs that one.
if [ "$COMMAND" = audit ]; then
  toolchain=$(cd "$GITHUB_ACTION_PATH/skills/rustsure/tool" && rustup show active-toolchain 2> /dev/null) || true
  if [ -n "$toolchain" ]; then export RUSTUP_TOOLCHAIN=${toolchain%% *}; fi
fi

# xargs knows quotes. A backslash is part of a Windows path here. The words are printed by
# bash, because the program `printf` of Ubuntu 26.04 leaves out a `--`.
words=$(xargs -n1 "$BASH" -c 'printf "%s\n" "$1"' word <<< "${ARGS//\\/\\\\}")
extra=()
dir=.
last=
options=yes
while IFS= read -r word; do
  if [ -z "$word" ]; then continue; fi
  if [ "$word" = -- ]; then options=; fi
  if [ -n "$options" ] && [ "$last" = --dir ]; then dir=$word; fi
  extra+=("$word")
  last=$word
done <<< "$words"

here() { git -C "$dir" "$@" 2> /dev/null; }

# In a container the files belong to somebody else, and git would refuse to read them.
if ! here rev-parse --git-dir > /dev/null; then
  at=${GIT_CONFIG_COUNT:-0}
  export GIT_CONFIG_COUNT=$((at + 1)) "GIT_CONFIG_KEY_$at=safe.directory" "GIT_CONFIG_VALUE_$at=*"
fi

# Looks for a commit or branch that shares history with this one, and sets `base`.
# A runner knows other branches only as `origin/<name>`.
meets() {
  for base in "$1" "origin/$1"; do
    if here merge-base "$base" HEAD > /dev/null; then return; fi
  done
  base=
  return 1
}
# By default the checkout has one commit only. Then get the others.
find_base() {
  if meets "$1"; then return; fi
  if [ "$(here rev-parse --is-shallow-repository)" != true ]; then return 1; fi
  echo "The checkout has only a part of the history. Getting the rest."
  GIT_TERMINAL_PROMPT=0 git -C "$dir" fetch --quiet --unshallow || return 1
  meets "$1"
}

base=
wanted=$BASE
if [ -z "${wanted//0/}" ]; then wanted=; fi
if [ -z "$wanted" ] && [ -n "$PULL_BASE" ]; then
  wanted=$PULL_BASE
  # GitHub checks out a merge of the pull request. Its first parent is the branch as it is
  # now. The event can name an older commit, and then the work of others would be judged.
  parents=$(here cat-file commit HEAD | sed -n '/^$/q; s/^parent //p' | tr '\n' ' ') || true
  if [ "${parents#* }" = "$PULL_HEAD " ]; then wanted=${parents%% *}; fi
fi
if [ -z "$wanted" ]; then wanted=$QUEUE_BASE; fi
if [ -n "$wanted" ]; then
  if ! find_base "$wanted"; then
    base=$wanted
    if ! here rev-parse --verify --quiet "$wanted^{commit}" > /dev/null; then
      echo "rustsure: \`$wanted\` is not in this checkout. Add \`fetch-depth: 0\` to actions/checkout." |
        tee -a "$GITHUB_STEP_SUMMARY"
      exit 3
    fi
  fi
elif [ "$GITHUB_REF_TYPE" = branch ] && [ -n "$BEFORE" ]; then
  # A new branch has no commit before, only zeros. After a force push the old one is not
  # part of the history. Then judge everything that this branch adds to the main one.
  if [ -z "${BEFORE//0/}" ] || ! find_base "$BEFORE" || ! here merge-base --is-ancestor "$BEFORE" HEAD; then
    find_base "$MAIN_BRANCH" || true
  fi
fi

if [ -n "$base" ]; then set -- --base "$base"; else set --; fi
if [ "$ANNOTATIONS" = true ]; then set -- "$@" --github; fi
status=0
"$tool" "$COMMAND" "$@" "${extra[@]}" 2>&1 | tee "$RUNNER_TEMP/rustsure.txt" || status=${PIPESTATUS[0]}
{ echo '### rustsure'; echo '```text'; sed '/^::/d' "$RUNNER_TEMP/rustsure.txt"; echo '```'; } >> "$GITHUB_STEP_SUMMARY"
exit "$status"
