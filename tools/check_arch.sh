#!/usr/bin/env bash
set -euo pipefail

fail=0

check_forbidden() {
    local target="$1"
    local pattern="$2"
    local label="$3"
    if grep -rnE "$pattern" "$target"; then
        echo "Architecture boundary violation: $label" >&2
        fail=1
    fi
}

check_forbidden "src/error.rs" "crate::(domain|application|infrastructure|interface)\b" \
    "error must not depend on domain, application, infrastructure, or interface"
check_forbidden "src/domain" "crate::(application|infrastructure|interface)\b" \
    "domain must not depend on application, infrastructure, or interface"
check_forbidden "src/application" "crate::(infrastructure|interface)\b" \
    "application must not depend on infrastructure or interface"

# Keep RequestError translation inside infrastructure adapters rather than interface handlers.
while IFS= read -r file; do
    [[ "$file" == *_tests.rs ]] && continue
    if awk '
        /^[[:space:]]*#\[cfg\(test\)\][[:space:]]*$/ { in_test = 1 }
        !in_test && /(^|[^A-Za-z0-9_])RequestError([^A-Za-z0-9_]|$)/ {
            printf "%s:%d:%s\n", FILENAME, NR, $0
            found = 1
        }
        END { exit(found ? 0 : 1) }
    ' "$file"; then
        echo "Architecture boundary violation: interface non-test code must not depend directly on infrastructure RequestError ($file)" >&2
        fail=1
    fi
done < <(find src/interface -type f -name '*.rs' | sort)

MAX_INLINE_TEST_LINES=300
MAX_LEGACY_INLINE_TEST_GROWTH=15
LEGACY_INLINE_TEST_ALLOWLIST=(
    "src/application/delete_media.rs"
    "src/application/file_index_import.rs"
    "src/application/media_source_observation.rs"
    "src/application/share_import.rs"
    "src/application/subscription/import_filter.rs"
    "src/application/subscription/manage.rs"
    "src/application/subscription/rescan.rs"
    "src/application/sync_strm.rs"
    "src/domain/import/policy.rs"
    "src/infrastructure/client/http.rs"
    "src/infrastructure/client/pan115.rs"
    "src/infrastructure/import/gateway.rs"
    "src/infrastructure/repo/file_index.rs"
    "src/infrastructure/repo/import_record.rs"
    "src/interface/cli/config.rs"
    "src/interface/cli/telegram_export.rs"
    "src/interface/http/config.rs"
    "src/interface/http/console.rs"
    "src/interface/http/emby_proxy.rs"
    "src/interface/http/library.rs"
    "src/interface/http/media_dirs.rs"
    "src/interface/telegram/file_index.rs"
)

is_legacy_allowlisted() {
    local target="$1"
    for item in "${LEGACY_INLINE_TEST_ALLOWLIST[@]}"; do
        if [[ "$item" == "$target" ]]; then
            return 0
        fi
    done
    return 1
}

inline_test_start_line() {
    awk '
        /^[[:space:]]*#\[cfg\(test\)\][[:space:]]*$/ { cfg_line = NR; next }
        cfg_line && /^[[:space:]]*#\[/ { next }
        cfg_line && /^[[:space:]]*mod[[:space:]]+[A-Za-z0-9_]+[[:space:]]*\{/ {
            if (!first_line) first_line = cfg_line
            cfg_line = 0
            next
        }
        { cfg_line = 0 }
        END { print (first_line ? first_line : 0) }
    ' "$1"
}

inline_test_lines() {
    local start_line
    start_line=$(inline_test_start_line "$1")
    if (( start_line == 0 )); then
        echo 0
    else
        local total
        total=$(wc -l < "$1")
        echo $(( total - start_line + 1 ))
    fi
}

resolve_diff_base() {
    if [[ -n "${CHECK_ARCH_BASE:-}" ]] && git rev-parse --verify "$CHECK_ARCH_BASE" >/dev/null 2>&1; then
        git merge-base "$CHECK_ARCH_BASE" HEAD 2>/dev/null || echo "$CHECK_ARCH_BASE"
        return 0
    fi
    if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        return 1
    fi
    for ref in origin/main main origin/master master; do
        if git rev-parse --verify "$ref" >/dev/null 2>&1; then
            local mb
            mb=$(git merge-base "$ref" HEAD 2>/dev/null || true)
            if [[ -n "$mb" ]]; then
                echo "$mb"
                return 0
            fi
        fi
    done
    if git rev-parse --verify HEAD >/dev/null 2>&1; then
        echo "HEAD"
        return 0
    fi
    return 1
}

diff_added_test_lines() {
    local file="$1"
    local base="$2"
    local test_start="$3"
    git diff --unified=0 "$base" -- "$file" | awk -v start="$test_start" '
        /^@@ / {
            if (match($0, /\+[0-9]+(,[0-9]+)?/)) {
                plus_part = substr($0, RSTART + 1, RLENGTH - 1)
                n = split(plus_part, parts, ",")
                hunk_start = parts[1] + 0
                hunk_len = (n >= 2 ? parts[2] + 0 : 1)
                if (hunk_len > 0) {
                    hunk_end = hunk_start + hunk_len - 1
                    if (hunk_end >= start) {
                        eff_start = (hunk_start > start ? hunk_start : start)
                        added += (hunk_end - eff_start + 1)
                    }
                }
            }
        }
        END { print added + 0 }
    '
}

while IFS= read -r file; do
    lines=$(inline_test_lines "$file")
    if (( lines > MAX_INLINE_TEST_LINES )) && ! is_legacy_allowlisted "$file"; then
        echo "Inline test module limit exceeded ($lines > $MAX_INLINE_TEST_LINES lines): $file — extract into sibling *_tests.rs" >&2
        fail=1
    fi
done < <(find src -type f -name '*.rs' | sort)

diff_base=""
if diff_base=$(resolve_diff_base); then
    :
else
    diff_base=""
fi

for legacy in "${LEGACY_INLINE_TEST_ALLOWLIST[@]}"; do
    if [[ ! -f "$legacy" ]]; then
        echo "Stale entry in LEGACY_INLINE_TEST_ALLOWLIST (missing file): $legacy" >&2
        fail=1
        continue
    fi
    lines=$(inline_test_lines "$legacy")
    if (( lines <= MAX_INLINE_TEST_LINES )); then
        echo "Extracted legacy test file no longer exceeds $MAX_INLINE_TEST_LINES lines ($lines): remove $legacy from LEGACY_INLINE_TEST_ALLOWLIST in tools/check_arch.sh" >&2
        fail=1
        continue
    fi
    if [[ -n "$diff_base" ]]; then
        test_start=$(inline_test_start_line "$legacy")
        if (( test_start > 0 )); then
            added=$(diff_added_test_lines "$legacy" "$diff_base" "$test_start")
            if (( added > MAX_LEGACY_INLINE_TEST_GROWTH )); then
                echo "Legacy inline test file grew by $added lines (> $MAX_LEGACY_INLINE_TEST_GROWTH) against $diff_base: $legacy — extract inline tests into sibling *_tests.rs and remove from LEGACY_INLINE_TEST_ALLOWLIST" >&2
                fail=1
            fi
        fi
    fi
done

exit "$fail"
