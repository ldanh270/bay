"""Measure cached run latency against a selected Docker-compatible client."""

import argparse
import json
import math
import subprocess
import time


def percentile(values, ratio):
    return round(values[math.ceil(len(values) * ratio) - 1], 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--client", default="docker")
    parser.add_argument("--context")
    parser.add_argument("--image", required=True)
    parser.add_argument("--warmups", type=int, default=10)
    parser.add_argument("--samples", type=int, default=100)
    args = parser.parse_args()
    if args.samples < 1 or args.warmups < 0:
        parser.error("--samples must be positive and --warmups must be nonnegative")

    client = [args.client, "--context", args.context] if args.context else [args.client]
    command = [*client, "run", "--pull=never", "--rm", "--network=none", "--read-only",
               "--cap-drop=ALL", "--security-opt=no-new-privileges", args.image, "/bin/true"]
    samples = []
    for index in range(args.warmups + args.samples):
        started = time.perf_counter_ns()
        subprocess.run(command, check=True, stdout=subprocess.DEVNULL, timeout=60)
        if index >= args.warmups:
            samples.append((time.perf_counter_ns() - started) / 1_000_000)
    samples.sort()
    print(json.dumps({"client": args.client, "context": args.context, "image": args.image,
                      "warmups": args.warmups, "samples": args.samples,
                      "p50_ms": percentile(samples, .50), "p95_ms": percentile(samples, .95)}))


if __name__ == "__main__":
    main()
