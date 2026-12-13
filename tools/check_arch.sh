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

exit "$fail"
