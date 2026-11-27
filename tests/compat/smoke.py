"""Reusable acceptance checks against Docker or an rdocker endpoint."""

import argparse
import json
import os
from pathlib import Path
from queue import Queue
import subprocess
from threading import Thread
import uuid


FIXTURES = Path(__file__).resolve().parent / "compose"
ALPINE = "alpine@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a"


def invoke(client, *args, status=0, env=None):
    result = subprocess.run([*client, *args], capture_output=True, text=True, timeout=90, env=env)
    if result.returncode != status:
        raise RuntimeError(f"{args}: expected exit {status}, got {result.returncode}\n{result.stderr}")
    return result.stdout.strip()


def check(actual, expected, what):
    if actual != expected:
        raise RuntimeError(f"{what}: expected {expected!r}, got {actual!r}")


def compose_args(project, *files):
    args = ["compose", "-p", project, "--env-file", str(FIXTURES / ".env")]
    for file in files:
        args.extend(("-f", str(FIXTURES / file)))
    return args


def check_config(client, reference):
    env = os.environ.copy()
    for key in ("RDOCKER_FIXTURE_GREETING", "RDOCKER_FIXTURE_EMPTY", "COMPOSE_PROFILES"):
        env.pop(key, None)
    env["RDOCKER_FIXTURE_EMPTY"] = ""
    fixtures = (
        ("main", compose_args("rdocker-config", "compose.yaml", "override.yaml", "build.yaml")),
        ("profiles", [*compose_args("rdocker-config", "config.yaml"), "--profile", "tools"]),
    )
    for name, args in fixtures:
        command = [*args, "config", "--format", "json"]
        model = json.loads(invoke(client, *command, env=env))
        if name == "main":
            check(model["services"]["probe"]["environment"],
                  {"GREETING": "rdocker-fixture", "EXTRA": "merged"}, "interpolation and overrides")
            check(model["services"]["artifact"]["build"]["network"], "none", "build network")
        else:
            check(set(model["services"]), {"primary", "tool"}, "profile and local include")
            service = model["services"]["primary"]
            check(service["environment"],
                  {"EMPTY": "", "DEFAULTED": "fallback", "DOLLAR": "$$VALUE",
                   "FROM_FILE": "value", "PRIORITY": "service"},
                  "empty/default interpolation and escaped dollar")
            check("env_file" in service, False, "resolved service environment file is omitted")
            check(service["ports"], [
                {"mode": "ingress", "host_ip": "127.0.0.1", "target": 80,
                 "published": "18080", "protocol": "tcp"},
                {"mode": "ingress", "target": 5353, "protocol": "udp"},
            ], "short port syntax")
            check(model["volumes"]["existing"], {"name": "existing", "external": True},
                  "external volume keeps its unqualified name")
            check(service["volumes"][1], {"type": "bind", "source": str(FIXTURES),
                                          "target": "/fixture", "read_only": True, "bind": {}},
                  "relative read-only bind mount")
        if reference:
            expected = json.loads(invoke(reference, *command, env=env))
            check(model, expected, f"normalized config for {name} matches reference")
    profiles = compose_args("rdocker-config", "config.yaml")
    check(invoke(client, *profiles, "config", "--profiles", env=env), "tools", "declared profiles")
    check(invoke(client, *profiles, "config", "--services", env=env), "primary", "default services")
    overrides = compose_args("rdocker-config", "config.yaml", "config-override.yaml")
    primary = json.loads(invoke(client, *overrides, "config", "--format", "json", env=env))["services"]["primary"]
    check("volumes" in primary, False, "reset removes inherited volumes")
    check(primary["ports"], [{"mode": "ingress", "target": 81, "published": "18081", "protocol": "tcp"}],
          "override replaces inherited ports")
    extends = compose_args("rdocker-config", "config-extends.yaml")
    extended = json.loads(invoke(client, *extends, "config", "--format", "json", env=env))["services"]
    check(set(extended), {"inherited"}, "extends does not import another project as services")
    check(extended["inherited"]["labels"], {"test.rdocker.inherited": "true"}, "extends inherits labels")
    check(extended["inherited"]["restart"], "unless-stopped", "service overrides an extended value")
    print("config OK (overrides, interpolation, build, profiles and include)")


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
    parser.add_argument("--reference-client", help="Compare normalized config against this executable")
    parser.add_argument("--level", choices=("config", "engine", "run", "compose", "build"), default="engine")
    args = parser.parse_args()
    client = [args.client, "--context", args.context] if args.context else [args.client]
    if args.level == "config":
        check_config(client, [args.reference_client] if args.reference_client else None)
        return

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
    compose = compose_args(project, "compose.yaml", "override.yaml")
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
    build = compose_args(project, "build.yaml")
    invoke(client, *build, "build")
    try:
        check(invoke(client, "run", "--rm", "--pull=never", "--network=none", image),
              "rdocker-built", "built image loaded into the selected engine")
    finally:
        invoke(client, "image", "rm", image)
    print("compose build OK (multi-stage Dockerfile and image export to the selected engine)")


if __name__ == "__main__":
    main()
