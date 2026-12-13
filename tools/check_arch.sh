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

MAX_INLINE_TEST_LINES=300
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
    "src/infrastructure/client/pan123.rs"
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

inline_test_lines() {
    awk '
        /^[[:space:]]*#\[cfg\(test\)\][[:space:]]*$/ { cfg_line = NR; next }
        cfg_line && /^[[:space:]]*#\[/ { next }
        cfg_line && /^[[:space:]]*mod[[:space:]]+[A-Za-z0-9_]+[[:space:]]*\{/ {
            if (!first_line) first_line = cfg_line
            cfg_line = 0
            next
        }
        { cfg_line = 0 }
        END {
            if (first_line) print (NR - first_line + 1)
            else print 0
        }
    ' "$1"
}

while IFS= read -r file; do
    lines=$(inline_test_lines "$file")
    if (( lines > MAX_INLINE_TEST_LINES )) && ! is_legacy_allowlisted "$file"; then
        echo "Inline test module limit exceeded ($lines > $MAX_INLINE_TEST_LINES lines): $file — extract into sibling *_tests.rs" >&2
        fail=1
    fi
done < <(find src -type f -name '*.rs' | sort)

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
    fi
done

exit "$fail"
