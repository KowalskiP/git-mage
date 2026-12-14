import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [bundleDir, gitTools] = process.argv.slice(2);
const installers = readdirSync(bundleDir).filter((name) => name.endsWith("-setup.exe"));
if (installers.length === 0) throw new Error(`No NSIS installer found in ${bundleDir}`);

const gitFiles = [
  "bin/git.exe",
  "ucrt64/bin/git.exe",
  "ucrt64/bin/git-lfs.exe",
  "usr/bin/sh.exe",
];
const sha256 = (path) => createHash("sha256").update(readFileSync(path)).digest("hex");

for (const installer of installers) {
  const directory = mkdtempSync(join(tmpdir(), "gitmage-windows-package-"));
  try {
    execFileSync("7z", [
      "x", join(bundleDir, installer), `-o${directory}`, "-y",
      "gitmage.exe", ...gitFiles.map((file) => `git-tools/${file}`),
    ], { stdio: ["ignore", "ignore", "inherit"] });
    if (!existsSync(join(directory, "gitmage.exe"))) {
      throw new Error(`${installer} is missing gitmage.exe`);
    }
    for (const file of gitFiles) {
      const installed = join(directory, "git-tools", file);
      if (!existsSync(installed) || sha256(installed) !== sha256(join(gitTools, file))) {
        throw new Error(`${installer} has a missing or incorrect git-tools/${file}`);
      }
    }
    console.log(`Verified Git, Git LFS and the Git shell in ${installer}`);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}
