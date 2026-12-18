.PHONY: hooks check-attribution check-no-python check-no-deps build test bench size size-prebuilt check check-quick commit

ATTRIBUTION_RANGE ?= --all

hooks:
	git config core.hooksPath .githooks

check-attribution:
	sh tools/check-attribution.sh $(ATTRIBUTION_RANGE)

check-no-python:
	@found=$$(git ls-files -- '*.py' '*.pyc' '*.pyi' 'requirements*.txt' 'pyproject.toml' 'Pipfile*' 'setup.cfg'); \
	if [ -n "$$found" ]; then echo "check-no-python: forbidden files:"; echo "$$found"; exit 1; fi; \
	echo "check-no-python: OK"

check-no-deps:
	@node -e 'const fs=require("fs");const {execSync}=require("child_process");const files=execSync("git ls-files -- package.json \"**/package.json\"").toString().split("\n").filter(Boolean);let bad=0;for(const f of files){const p=JSON.parse(fs.readFileSync(f,"utf8"));for(const k of ["dependencies","peerDependencies","optionalDependencies"]){for(const d of Object.keys(p[k]||{})){if(!d.startsWith("@sentropic/")){console.error(f+": "+k+": "+d);bad=1}}}}if(bad)process.exit(1);console.log("check-no-deps: OK ("+files.length+" manifests)")'

build:
	node tools/build.mjs

test: build
	node tools/run-tests.mjs

bench:
	@if [ "$${GITHUB_ACTIONS}" != "true" ]; then echo "bench: refuses to run outside CI (owner rule SZ 8.1)"; exit 1; fi
	# BENCH_BASE_ROOT is required in CI: the base runner judges the PR tree
	# (SZ 8.1). The one-time G-0 bootstrap is impossible once the base has
	# bench/ (run.mjs fails if the flag is set against a base with judges).
	node "$${BENCH_BASE_ROOT}/bench/run.mjs" --base-root "$${BENCH_BASE_ROOT}" --pr-root . --out tmp/bench-results $(BENCH_ARGS)

SIZE_BASE_ROOT ?= tmp/size-base
SIZE_BOOTSTRAP ?=
# The size recipe runs entirely from base judges: the base gate rebuilds the
# named core from PR sources at the base budget's path and judges the PR tree
# as data. Ambient RUSTFLAGS are appended by the gate, never discarded.
size: build
# CI has already built and transferred both trees. The named build still runs.
size size-prebuilt:
	@if [ -f "$(SIZE_BASE_ROOT)/tools/size-gate.mjs" ]; then \
		node "$(SIZE_BASE_ROOT)/tools/size-gate.mjs" --base-root "$(SIZE_BASE_ROOT)" --pr-root "$(CURDIR)" $(SIZE_BOOTSTRAP); \
	elif [ "$(SIZE_BOOTSTRAP)" = "--allow-g0-bootstrap" ]; then \
		echo "size: G-0 bootstrap: base has no size judges yet; PR judges as the declared one-time exception"; \
		node tools/size-gate.mjs --base-root "$(SIZE_BASE_ROOT)" --pr-root "$(CURDIR)" --allow-g0-bootstrap; \
	else \
		echo "size: base judges missing at $(SIZE_BASE_ROOT) (SZ §8.1): create the base worktree first, e.g. git worktree add tmp/size-base <base-sha>; failing closed"; exit 1; \
	fi

check: check-attribution check-no-python check-no-deps size
	node tools/check.mjs

check-quick: check-attribution check-no-python check-no-deps build
	node tools/check.mjs --quick

commit:
	@test -n "$(MSG)" || { echo 'usage: make commit MSG="type: subject"'; exit 1; }
	git commit -m "$(MSG)"
