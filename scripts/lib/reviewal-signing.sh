# Sourced by scripts/bundle-reviewal and scripts/release-reviewal. Sets SIGN_IDENTITY to a
# certificate's SHA-1, or "-" for ad hoc, from REVIEWAL_SIGNING unless it's already set.
#
# By SHA-1 rather than name: two certificates with the same name make codesign refuse it.

reviewal_identity_hash() {
    security find-identity -v -p codesigning | awk -F'"' -v prefix="$1" '
        index($2, prefix) == 1 { split($1, f, " "); print f[2]; exit }'
}

reviewal_identity_name() {
    security find-identity -v -p codesigning | awk -F'"' -v hash="$1" '
        index($1, hash) { print $2; exit }'
}

if [[ -z "${SIGN_IDENTITY:-}" ]]; then
    case "${REVIEWAL_SIGNING:-auto}" in
        auto)
            SIGN_IDENTITY="$(reviewal_identity_hash "Developer ID Application:")"
            [[ -n "$SIGN_IDENTITY" ]] || SIGN_IDENTITY="$(reviewal_identity_hash "Apple Development:")"
            [[ -n "$SIGN_IDENTITY" ]] || SIGN_IDENTITY="-"
            ;;
        developer-id)
            SIGN_IDENTITY="$(reviewal_identity_hash "Developer ID Application:")"
            if [[ -z "$SIGN_IDENTITY" ]]; then
                echo "There's no Developer ID Application certificate in your keychains." >&2
                security find-identity -v -p codesigning >&2 || true
                exit 1
            fi
            ;;
        adhoc) SIGN_IDENTITY="-" ;;
        *)
            echo "REVIEWAL_SIGNING is auto, developer-id or adhoc, not '$REVIEWAL_SIGNING'." >&2
            exit 1
            ;;
    esac
fi
export SIGN_IDENTITY
