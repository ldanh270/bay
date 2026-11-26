"""Reusable acceptance checks against Docker or an rdocker endpoint."""

import argparse
import json
from pathlib import Path
import subprocess
import uuid


FIXTURES = Path(__file__).resolve().parent / "compose"
ALPINE = "alpine@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a"


def invoke(client, *args, status=0):
    result = subprocess.run([*client, *args], capture_output=True, text=True, timeout=90)
    if result.returncode != status:
        raise RuntimeError(f"{args}: expected exit {status}, got {result.returncode}\n{result.stderr}")
    return result.stdout.strip()


def check(actual, expected, what):
    if actual != expected:
        raise RuntimeError(f"{what}: expected {expected!r}, got {actual!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--client", default="docker")
    parser.add_argument("--context")
    parser.add_argument("--level", choices=("engine", "run", "compose", "build"), default="engine")
    args = parser.parse_args()
    client = [args.client, "--context", args.context] if args.context else [args.client]

    version = json.loads(invoke(client, "version", "--format", "{{json .Server}}"))
    check(version["Os"], "linux", "server OS")
    check(invoke(client, "info", "--format", "{{.OSType}}"), "linux", "info OS")
    print(f"engine OK ({version['Platform']['Name']}, API {version['ApiVersion']})")
    if args.level == "engine":
        return

    output = invoke(client, "run", "--pull=never", "--rm", "--network=none", "--cap-drop=ALL",
                    "--read-only", ALPINE, "sh", "-c", 'printf "pid=%s\n" "$$"; exit 7', status=7)
    check(output, "pid=1", "foreground stdout and PID namespace")
    print("run OK (PID 1, stdout, exit 7)")
    if args.level == "run":
        return

    project = f"rdocker-compat-{uuid.uuid4().hex[:12]}"
    compose = ["compose", "-p", project, "--env-file", str(FIXTURES / ".env"),
               "-f", str(FIXTURES / "compose.yaml"), "-f", str(FIXTURES / "override.yaml")]
    model = json.loads(invoke(client, *compose, "config", "--format", "json"))
    check(model["services"]["probe"]["environment"],
          {"GREETING": "rdocker-fixture", "EXTRA": "merged"}, "Compose interpolation and overrides")
    try:
        invoke(client, *compose, "up", "-d", "--wait", "--pull", "never")
        check(invoke(client, *compose, "exec", "-T", "probe", "printenv", "EXTRA"), "merged", "compose exec")
        logs = invoke(client, *compose, "logs", "--no-log-prefix", "probe")
        check(logs.splitlines()[0], "rdocker-fixture", "compose logs")
        invoke(client, *compose, "down")
        check(invoke(client, "volume", "inspect", f"{project}_data", "--format", "{{.Name}}"),
              f"{project}_data", "named volume survives down")
    finally:
        invoke(client, *compose, "down", "--volumes")
    print("compose OK (YAML, interpolation, merge, healthcheck, exec, logs and volume retention)")
    if args.level == "compose":
        return

    image = f"{project}:build"
    invoke(client, "build", "--network", "none", "-t", image, str(FIXTURES))
    try:
        check(invoke(client, "run", "--rm", "--pull=never", "--network=none", image),
              "rdocker-built", "built image loaded into the selected engine")
    finally:
        invoke(client, "image", "rm", image)
    print("build OK (multi-stage Dockerfile and default builder image export)")


if __name__ == "__main__":
    main()
