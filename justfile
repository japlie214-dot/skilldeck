dev:
    npm --prefix web run dev

test:
    cargo test --workspace
    npm --prefix web run typecheck

release:
    npm --prefix web install
    npm --prefix web run build
    cargo build --release -p skilldeck-cli
