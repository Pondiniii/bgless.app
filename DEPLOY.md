# Deploy

## 1. Build backend

```bash
cargo build --release --manifest-path rust-api/Cargo.toml
```

## 2. Build frontend

```bash
npm --prefix frontend-svelte ci
npm --prefix frontend-svelte run build
cp -r frontend-svelte/dist/* frontend/
```

## 3. Build app image

```bash
podman build -t bglessapp-app:latest -f Containerfile .
```

## 4. Push to registry

```bash
REGISTRY_HOST=<your-registry>
podman tag bglessapp-app:latest ${REGISTRY_HOST}/bglessapp-app:latest
podman push ${REGISTRY_HOST}/bglessapp-app:latest
```

## 5. Upgrade bootc host

```bash
bootc upgrade
reboot
```
