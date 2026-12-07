/**
 * Checks for a new Mago release and, when there is one, bumps the
 * dependency and runs the checks. It doesn't commit or publish anything: the
 * daily maintenance automation runs it locally, then does any fixing, review,
 * PR and release itself.
 *
 * Exits with code 1 when the checks fail after a bump.
 */
import { $, CargoToml, getLatestCrateVersion, semver } from "automation";

// The Mago crates in Cargo.toml. Mago releases them together, so they're all bumped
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

// a failing check is left for the maintenance automation to fix, and it also
// reviews every minor bump for new or changed options, so this only reports.
$.logStep("Running checks (test + clippy)...");
const checks = await runChecks();
const summary = `Updated Mago ${currentFormatter} -> ${latestFormatter} (${isPatchBump ? "patch" : "minor"}).`;
if (!checks.passed) {
  $.log(checks.output);
  $.logError("Error", `${summary} Checks failed.`);
  Deno.exit(1);
}
$.log(`${summary} Checks passed.`);

// the checks a release has to pass. clippy denies warnings like CI does, and
// the wasm release build is included because that is what actually ships.
// `inheritPiped` + `captureCombined` streams the output live while also
// capturing it for the summary at the end.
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
