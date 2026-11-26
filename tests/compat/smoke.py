"""Reusable acceptance checks against Docker or an rdocker endpoint."""

import argparse
import json
from pathlib import Path
from queue import Queue
import subprocess
from threading import Thread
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


def check_follow(client, compose):
    command = [*client, *compose, "logs", "--follow", "--no-color", "--no-log-prefix", "probe"]
    with subprocess.Popen(command, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as process:
        lines = Queue()

        def relay_output():
            for line in process.stdout:
                lines.put(line.strip())
            lines.put(None)

        reader = Thread(target=relay_output, daemon=True)
        reader.start()
        try:
            check(lines.get(timeout=15), "rdocker-fixture", "follow replays existing output")
            check(process.poll(), None, "follow is still attached")
            invoke(client, *compose, "exec", "-T", "probe", "touch", "/tmp/finish")
            check(lines.get(timeout=15), "follow-live", "follow receives new output")
        finally:
            if process.poll() is None:
                process.kill()
            reader.join(timeout=5)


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
    invoke(client, *compose, "pull", "--policy", "missing")
    try:
        invoke(client, *compose, "up", "-d", "--wait", "--wait-timeout", "25", "--pull", "never")
        probe = invoke(client, *compose, "ps", "-q", "probe")
        check(invoke(client, "inspect", "--format", "{{.State.Health.Status}}", probe), "healthy", "healthcheck")
        check(invoke(client, "network", "inspect", f"{project}_default", "--format", "{{.Driver}}"), "bridge", "Compose network driver")
        check(invoke(client, *compose, "exec", "-T", "probe", "printenv", "EXTRA"), "merged", "compose exec")
        check(invoke(client, *compose, "exec", "-T", "probe", "wget", "-qO-", "http://server:8080/"),
              "bridge-ready", "service DNS and HTTP over the bridge")
        invoke(client, *compose, "exec", "-T", "probe", "sh", "-c", "echo retained > /data/proof")
        check_follow(client, compose)
        invoke(client, *compose, "down")
        check(invoke(client, "volume", "inspect", f"{project}_data", "--format", "{{.Name}}"),
              f"{project}_data", "named volume survives down")
        invoke(client, *compose, "up", "-d", "--wait", "--wait-timeout", "25", "--pull", "never")
        check(invoke(client, *compose, "exec", "-T", "probe", "cat", "/data/proof"),
              "retained", "volume contents survive recreation")
    finally:
        invoke(client, *compose, "down", "--volumes")
    check(invoke(client, "volume", "ls", "-q", "--filter", f"label=com.docker.compose.project={project}"),
          "", "down --volumes removes project volume")
    print("compose OK (bridge DNS and HTTP, healthcheck, exec, live logs and persistent volumes)")
    if args.level == "compose":
        return

    image = f"{project}-artifact:latest"
    build = ["compose", "-p", project, "--env-file", str(FIXTURES / ".env"),
             "-f", str(FIXTURES / "build.yaml")]
    invoke(client, *build, "build")
    try:
        check(invoke(client, "run", "--rm", "--pull=never", "--network=none", image),
              "rdocker-built", "built image loaded into the selected engine")
    finally:
        invoke(client, "image", "rm", image)
    print("compose build OK (multi-stage Dockerfile and image export to the selected engine)")


if __name__ == "__main__":
    main()
