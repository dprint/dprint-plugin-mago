/**
 * This script checks for any Mago updates and then automatically
 * publishes a new version of the plugin if so.
 */
import { $, CargoToml, getLatestCrateVersion, semver } from "automation";
import { aiFixMagoUpdate } from "./ai_fix.ts";

// the Mago crates in Cargo.toml. Mago releases them together, so they're all bumped
// together to keep their minimum versions in step with the formatter.
const magoCrates = ["mago-allocator", "mago-database", "mago-formatter", "mago-php-version"] as const;
type MagoCrate = typeof magoCrates[number];
type MagoVersions = Record<MagoCrate, string>;

const rootDirPath = $.path(import.meta.dirname!).parentOrThrow();
const cargoToml = new CargoToml(rootDirPath.join("Cargo.toml"));
const currentVersions = getMagoCargoTomlVersions(cargoToml.text());

$.logStep("Getting latest versions from crates.io...");
const latestVersions = await getLatestMagoVersions();
const currentFormatter = currentVersions["mago-formatter"];
const latestFormatter = latestVersions["mago-formatter"];

if (currentFormatter === latestFormatter) {
  $.log("No new formatter updates found. Exiting.");
  Deno.exit(0);
}

$.log("Found new versions:");
const updatedCrates = magoCrates.filter((crate) => currentVersions[crate] !== latestVersions[crate]);
for (const crate of updatedCrates) {
  $.log(`  ${crate}: ${currentVersions[crate]} -> ${latestVersions[crate]}`);
}

$.logStep("Updating rust-toolchain.toml...");
await updateRustToolchain(latestFormatter);

$.logStep("Updating Cargo.toml...");
const isPatchBump = semver.parse(currentFormatter).major === semver.parse(latestFormatter).major
  && semver.parse(currentFormatter).minor === semver.parse(latestFormatter).minor;

for (const crate of updatedCrates) {
  cargoToml.replaceAll(
    `${crate} = "${currentVersions[crate]}"`,
    `${crate} = "${latestVersions[crate]}"`,
  );
}

// Verify the update. A clean patch bump publishes exactly as before. A minor
// bump always gets an AI review (Mago may have added settings without breaking
// the build), and a patch bump that fails the checks gets an AI fix attempt.
$.logStep("Running checks (test + clippy)...");
const checks = await runChecks();

if (!isPatchBump || !checks.passed) {
  if (checks.passed) {
    $.logStep("Minor Mago update — running AI review for new/changed settings...");
  } else {
    $.logStep("Patch update failed the checks — running AI fix...");
  }
  await aiFixMagoUpdate({
    isPatchBump,
    fromVersion: currentFormatter,
    toVersion: latestFormatter,
    checksPassed: checks.passed,
    // hand the failing output to the AI so it can go straight to fixing
    // instead of re-running the checks just to rediscover the errors.
    checkOutput: checks.output,
  });

  // the AI must leave the project in a passing state, otherwise fail the
  // workflow (nothing gets published and the maintainer is notified).
  $.logStep("Re-running checks after AI changes...");
  await assertChecks();
}

if (Deno.args.includes("--skip-publish")) {
  Deno.exit(0);
}

$.logStep(`Committing Mago version bump commit...`);
await $`git add .`;
const message = `${isPatchBump ? "fix" : "feat"}: update to Mago ${latestFormatter}`;
await $`git commit -m ${message}`;

$.logStep("Bumping version in Cargo.toml...");
// reload from disk before bumping: the AI may have edited Cargo.toml (e.g.
// swapping a dependency), and the in-memory copy loaded at startup is stale.
// Writing the stale copy here would clobber those edits.
const releaseCargoToml = new CargoToml(rootDirPath.join("Cargo.toml"));
releaseCargoToml.bumpCargoTomlVersion(isPatchBump ? "patch" : "minor");

// release
const newVersion = releaseCargoToml.version();
$.logStep(`Committing and publishing ${newVersion}...`);
await $`git add .`;
await $`git commit -m ${newVersion}`;
await $`git push origin main`;
await $`git tag ${newVersion}`;
await $`git push origin ${newVersion}`;

// the checks that must pass before publishing. clippy is included because CI
// (and Codex) run it with warnings denied, so a clippy warning is as breaking
// as a test failure, and the wasm release build is included because that is
// what actually ships. `inheritPiped` + `captureCombined` streams the output
// to the CI log live while also capturing it so a failure can be handed to the
// AI.
async function runChecks(): Promise<{ passed: boolean; output: string }> {
  const results = [];
  for (const command of checkCommands()) {
    results.push(await capture(command()));
  }
  const failures = results.filter((r) => r.code !== 0);
  return {
    passed: failures.length === 0,
    output: failures.map((r) => r.combined).join("\n\n"),
  };
}

function capture(command: ReturnType<typeof $>) {
  return command
    .stdout("inheritPiped")
    .stderr("inheritPiped")
    .captureCombined()
    .noThrow();
}

// same checks as `runChecks`, but throws on the first failure so the workflow
// aborts before anything is committed, tagged, or published.
async function assertChecks(): Promise<void> {
  for (const command of checkCommands()) {
    await command();
  }
}

// a function (not a top-level const) so it is hoisted -- `runChecks` is called
// from top-level code above before a const declared here would be initialized.
function checkCommands() {
  return [
    () => $`cargo test`,
    () => $`cargo clippy --all-targets --all-features -- -D warnings`,
    () => $`cargo build --target wasm32-unknown-unknown --features wasm --release`,
  ];
}

function getMagoCargoTomlVersions(text: string): MagoVersions {
  const versions = {} as MagoVersions;
  for (const crate of magoCrates) {
    const version = text.match(new RegExp(`^${crate} = "([^"]+)"`, "m"))?.[1];
    if (version == null) {
      throw new Error(`Could not find ${crate} version in Cargo.toml.`);
    }
    $.logLight(`Found ${crate} version in Cargo.toml:`, version);
    versions[crate] = version;
  }
  return versions;
}

async function getLatestMagoVersions(): Promise<MagoVersions> {
  const versions = await Promise.all(magoCrates.map((crate) => getLatestVersion(crate)));
  return Object.fromEntries(magoCrates.map((crate, i) => [crate, versions[i]])) as MagoVersions;
}

async function updateRustToolchain(magoVersion: string) {
  const content = await $.request(
    `https://api.github.com/repos/carthage-software/mago/contents/Cargo.toml?ref=${encodeURIComponent(magoVersion)}`,
  ).header(getGitHubHeaders()).text();
  const match = content.match(/rust-version\s*=\s*"([^"]+)"/);
  if (match == null) {
    throw new Error("Could not find rust-version in mago's Cargo.toml.");
  }
  const magoRustVersion = match[1];
  const toolchainPath = rootDirPath.join("rust-toolchain.toml");
  const localContent = toolchainPath.readTextSync();
  const localMatch = localContent.match(/channel\s*=\s*"([^"]+)"/);
  if (localMatch == null) {
    throw new Error("Could not find channel in local rust-toolchain.toml.");
  }
  if (localMatch[1] !== magoRustVersion) {
    $.log(`Updating Rust toolchain: ${localMatch[1]} -> ${magoRustVersion}`);
    toolchainPath.writeTextSync(localContent.replace(localMatch[0], `channel = "${magoRustVersion}"`));
  } else {
    $.log(`Rust toolchain already at ${magoRustVersion}.`);
  }
}

async function getLatestVersion(crateName: string): Promise<string> {
  const { version } = await getLatestCrateVersion(crateName);
  $.logLight(`Latest ${crateName} version on crates.io:`, version);
  return version;
}

// Asks the GitHub API for raw file content. It authenticates when there's a
// token, since unauthenticated requests get rate limited on the runners' shared IPs.
function getGitHubHeaders(): Record<string, string> {
  const token = Deno.env.get("GITHUB_TOKEN");
  return {
    accept: "application/vnd.github.raw+json",
    ...(token ? { authorization: `Bearer ${token}` } : {}),
  };
}
