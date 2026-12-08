import { spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../../..");

export interface RunningSgsServer {
  baseUrl: string;
  port: number;
  adminPasscode: string;
  replaysDir: string;
  stop: () => Promise<void>;
}

export interface StartServerOptions {
  fixedSeed?: number;
  aiMinStepDelayMs?: number;
  aiMaxThinkMs?: number;
}

export async function startSgsServer(
  options: StartServerOptions = {},
): Promise<RunningSgsServer> {
  const binaryPath = path.join(
    repoRoot,
    "target",
    "debug",
    process.platform === "win32" ? "sgs-server.exe" : "sgs-server",
  );
  const webDistDir = path.join(repoRoot, "web", "dist");
  const replaysDir = fs.mkdtempSync(path.join(os.tmpdir(), "sgs-e2e-replays-"));

  if (!fs.existsSync(binaryPath)) {
    throw new Error(
      `sgs-server binary not found at ${binaryPath}; run 'cargo build -p sgs-server' first`,
    );
  }
  if (!fs.existsSync(path.join(webDistDir, "index.html"))) {
    throw new Error(
      `web/dist/index.html not found at ${webDistDir}; run 'npm run build' in web/ first`,
    );
  }

  const args = [
    "--host",
    "::",
    "--port",
    "0",
    "--web-dir",
    webDistDir,
    "--replays-dir",
    replaysDir,
  ];
  if (options.fixedSeed !== undefined) {
    args.push("--fixed-seed", String(options.fixedSeed));
  }
  if (options.aiMinStepDelayMs !== undefined) {
    args.push("--ai-min-step-delay-ms", String(options.aiMinStepDelayMs));
  }
  if (options.aiMaxThinkMs !== undefined) {
    args.push("--ai-max-think-ms", String(options.aiMaxThinkMs));
  }

  const child: ChildProcess = spawn(binaryPath, args, {
    stdio: ["ignore", "pipe", "pipe"],
    env: { ...process.env, RUST_LOG: "info" },
  });

  let stdoutBuf = "";
  let stderrBuf = "";
  let port: number | null = null;
  let adminPasscode: string | null = null;

  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(
        new Error(
          `Timed out waiting for sgs-server startup.\nstdout:\n${stdoutBuf}\nstderr:\n${stderrBuf}`,
        ),
      );
    }, 10_000);

    const checkReady = () => {
      if (port === null) {
        const match = stdoutBuf.match(/SGS server listening on .*:(\d+)/);
        if (match) {
          port = Number(match[1]);
        }
      }
      if (adminPasscode === null) {
        const match = stdoutBuf.match(
          /Admin host takeover passcode \(one-time\):\s*([A-Z0-9-]+)/,
        );
        if (match) {
          adminPasscode = match[1];
        }
      }
      if (port !== null && adminPasscode !== null) {
        clearTimeout(timer);
        resolve();
      }
    };

    child.stdout?.on("data", (chunk: Buffer) => {
      stdoutBuf += chunk.toString("utf8");
      checkReady();
    });
    child.stderr?.on("data", (chunk: Buffer) => {
      stderrBuf += chunk.toString("utf8");
    });
    child.once("exit", (code) => {
      clearTimeout(timer);
      reject(
        new Error(
          `sgs-server exited prematurely with code ${code}.\nstdout:\n${stdoutBuf}\nstderr:\n${stderrBuf}`,
        ),
      );
    });
  });

  if (port === null || adminPasscode === null) {
    throw new Error("Failed to parse sgs-server port or passcode");
  }

  const stop = async () => {
    if (child.exitCode === null) {
      child.kill("SIGTERM");
      await new Promise<void>((resolve) => {
        const force = setTimeout(() => {
          child.kill("SIGKILL");
          resolve();
        }, 3_000);
        child.once("exit", () => {
          clearTimeout(force);
          resolve();
        });
      });
    }
    fs.rmSync(replaysDir, { recursive: true, force: true });
  };

  return {
    baseUrl: `http://127.0.0.1:${port}`,
    port,
    adminPasscode,
    replaysDir,
    stop,
  };
}
