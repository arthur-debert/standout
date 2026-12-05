# shellcheck shell=bash
# Locates Nix and re-runs a repository script inside this checkout's dev shell.
# Sourced by the scripts that need the pinned tools.

standout_nix_bin() {
	local candidate
	for candidate in "$(command -v nix || true)" /nix/var/nix/profiles/default/bin/nix "$HOME/.nix-profile/bin/nix"; do
		if [[ -n $candidate && -x $candidate ]]; then
			printf '%s\n' "$candidate"
			return 0
		fi
	done
	echo "nix is not installed (looked on PATH, /nix/var/nix/profiles/default/bin, ~/.nix-profile/bin); see README.md, Development" >&2
	return 1
}

# A Git flake reference also works in shallow clones and paths with spaces.
standout_flake_ref() {
	printf 'git+file://%s?shallow=1\n' "${1// /%20}"
}

# The profile keeps each checkout's shell from garbage collection.
standout_shell_profile() {
	printf '%s/standout-%s-shell\n' "$(git -C "$1" rev-parse --absolute-git-dir)" "$2"
}

# Matches the shellId that flake.nix hashes into STANDOUT_NIX_SHELL.
standout_shell_id() {
	local hash=sha256sum
	command -v sha256sum >/dev/null || hash="shasum -a 256"
	cat "$1/flake.nix" "$1/flake.lock" "$1/rust-toolchain.toml" "$1/scripts/cache-env.sh" | $hash | awk '{print $1}'
}

# Returns when already inside the dev shell NAME (default or release) of the
# current inputs; otherwise re-runs SCRIPT in it, without shell startup files
# so they cannot reorder PATH.
standout_enter_named_shell() {
	local name=$1 repo=$2 script=$3 id nix ref
	shift 3
	id=$(standout_shell_id "$repo")
	ref=$(standout_flake_ref "$repo")
	if [[ $name != default ]]; then
		id="$name-$id"
		ref="$ref#$name"
	fi
	[[ ${STANDOUT_NIX_SHELL:-} == "$id" ]] && return 0
	if [[ ${STANDOUT_NIX_ENTERING:-} == "$id" ]]; then
		echo "the $name dev shell of $repo did not set STANDOUT_NIX_SHELL to $id; see flake.nix" >&2
		exit 1
	fi
	nix=$(standout_nix_bin) || exit 1
	STANDOUT_NIX_ENTERING=$id exec "$nix" develop "$ref" \
		--profile "$(standout_shell_profile "$repo" "$name")" -c bash --norc --noprofile "$script" "$@"
}

standout_enter_nix_shell() {
	standout_enter_named_shell default "$@"
}
