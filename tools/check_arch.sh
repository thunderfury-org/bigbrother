#!/usr/bin/env bash
set -euo pipefail

fail=0

# Layer boundaries (domain/application/config/http/telegram/clients/infra/web-assets)
# are enforced by Cargo workspace dependencies.

MAX_INLINE_TEST_LINES=300
LEGACY_INLINE_TEST_ALLOWLIST=()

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

if (( ${#LEGACY_INLINE_TEST_ALLOWLIST[@]} > 0 )); then
    echo "LEGACY_INLINE_TEST_ALLOWLIST must remain empty; extract inline tests into sibling *_tests.rs files" >&2
    fail=1
fi

while IFS= read -r file; do
    lines=$(inline_test_lines "$file")
    if (( lines > MAX_INLINE_TEST_LINES )); then
        echo "Inline test module limit exceeded ($lines > $MAX_INLINE_TEST_LINES lines): $file — extract into sibling *_tests.rs" >&2
        fail=1
    fi
done < <(find crates src tests -type f -name '*.rs' 2>/dev/null | sort)

exit "$fail"
