# Getting Started with Bay

This guide walks you through installing Bay and running your first container,
image build, and Compose stack.

## 1. Install Bay

- **Windows 10 / 11 (x64):** Run `bay-setup-x64.exe`. The installer provisions a
  private WSL 2 distribution (`bay`) running `bayd` and `youki`, installs
  **Bay Desktop**, and adds `bay.exe` to your user `PATH`.
- **Linux / WSL 2:** Build and install `bay` and `bayd` from source — see
  [Installation](installation.md).

## 2. Verify Your Installation

Open a new terminal (or **Bay PowerShell** from the Start menu) and run:

```bash
bay --version
bay info
```

## 3. Run Your First Container

```bash
bay run --rm alpine echo "Hello from Bay!"
```

Run a background web server with port forwarding and automatic restart:

```bash
bay run -d --name hello-web --restart=unless-stopped -p 8080:80 nginx:alpine
bay ps
bay logs hello-web
bay stop hello-web
bay rm hello-web
```

## 4. Build an Image and Run Compose

Create a `Dockerfile` and `compose.yaml` in your project directory, then run:

```bash
bay compose up -d --build
bay compose ps
bay compose logs -f
bay compose down
```

## Next Steps

- [Usage Guide](usage.md) — full CLI, Compose, and build reference
- [Architecture](architecture.md) — how Bay's pure-Rust engine works under the hood
- [Operations](operations.md) — troubleshooting, upgrades, and backups
