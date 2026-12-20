# Keep product behavior in tools/thekernel.py. Only discovery runs outside
# the development environment; make with no arguments never starts a VM.
.DEFAULT_GOAL := help
SMP ?= 4
RUN_CPUS ?= $(SMP)
# Matches the product default in tools/thekernel.py; 512M guests also boot
# but run with a much smaller per-file page cache tier.
MEMORY ?= 1G
ACCEL ?= kvm
# Wall-clock kill switch for forgotten guests. One hour keeps an interactive
# shell session from dying mid-use while still reaping abandoned runs.
TIMEOUT ?= 3600
# 2 parallel rustc jobs stay well inside the 8G scope limit on the reference
# development host while keeping cold builds tolerable.
CARGO_JOBS ?= 2
SUITE ?= host
TIER ?= daily
RUN_ARGS ?=
# The desktop also builds WebKit, whose compiler needs a larger container
# budget. The compose service is still short-lived and never auto-started.
DEV_MEMORY ?= 8g

DEV_RUN = ./tools/dev/dev-run.sh
# `THEKERNEL_STATE_DIR` is a host-only override used by a few hardware and
# research helpers. It must not leak into the container, whose cache lives in
# its named HOME volume.
DEV_ENV = env -u THEKERNEL_STATE_DIR THEKERNEL_DEV_MEMORY=$(DEV_MEMORY) CARGO_BUILD_JOBS=$(CARGO_JOBS)

.PHONY: help plan run run-gui run-existing bootstrap build lint lint-strict test bench verify clean \
	docker-clean host-cleanup

help:
	@printf '%s\n' 'TheKernel | x86_64' ''
	@awk -F ':.*## ' '/^[a-z-]+:.*## / {printf "  %-16s %s\n", $$1, $$2}' $(firstword $(MAKEFILE_LIST))
	@printf '%s\n' '' 'Examples:' '  make test PACKAGE=tk-linux-ipc' '  make plan TIER=full' '  make run ACCEL=tcg' '  See docs/README.md for setup, test scopes and storage.'

plan: ## Show verification stages without starting Docker or running checks
	@python3 -B tools/thekernel.py verify --tier $(TIER) --list

run: ## Build and boot a shell (ACCEL=kvm or tcg)
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py run --profile shell --interactive \
		--smp $(SMP) --run-cpus $(RUN_CPUS) --memory $(MEMORY) \
		--accel $(ACCEL) --timeout $(TIMEOUT) $(RUN_ARGS)

run-existing: ## Boot a matching shell build without rebuilding
	$(MAKE) run RUN_ARGS="--no-build $(RUN_ARGS)"

# Reuse desktop images; RUN_ARGS=--build updates them before starting.
run-gui: MEMORY = 2G
run-gui: DEV_MEMORY = 16g
run-gui: ## Open Weston; set RUN_ARGS=--build on first use
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py run-gui \
		--smp $(SMP) --run-cpus $(RUN_CPUS) --memory $(MEMORY) \
		--accel $(ACCEL) --timeout $(TIMEOUT) $(RUN_ARGS)

bootstrap: ## Install the pinned toolchain and build helper
	$(DEV_ENV) $(DEV_RUN) ./tools/dev/setup-toolchain.sh

build: ## Build the kernel, root filesystem and UEFI boot image
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py build --smp $(SMP) --memory $(MEMORY) $(RUN_ARGS)

lint: ## Check the product configuration
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py lint --smp $(SMP) --memory $(MEMORY) $(RUN_ARGS)

lint-strict: ## Check the entire workspace with warnings denied (not CI)
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py lint --workspace --deny-warnings

test: ## Run one SUITE (default: host); PACKAGE selects one host crate
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py test --suite $(SUITE) $(if $(PACKAGE),--package $(PACKAGE)) $(RUN_ARGS)

bench: SUITE = all
bench: ## Run a KVM comparison (SUITE=all by default)
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py bench --suite $(SUITE) $(RUN_ARGS)

verify: ## Run TIER=static, daily (default), full, hosted-kvm or hardware
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py verify --tier $(TIER)

clean: ## Remove generated product outputs and run logs
	$(DEV_ENV) $(DEV_RUN) ./tools/thekernel.py clean

host-cleanup: ## Remove obsolete TheKernel host services and containers
	./tools/dev/host-cleanup.sh --fix

# The named volume can contain the user's desktop home, not just build inputs.
docker-clean: ## Remove only the local development image; preserve the home volume
	docker image rm thekernel-dev:local
