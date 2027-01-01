# The web client for a NAS or home server, built from nothing but this repository: docker build -t mountli .
FROM node:26-bookworm-slim AS interface
WORKDIR /src
COPY package.json package-lock.json ./
RUN npm ci --ignore-scripts
COPY . .
RUN npm run build

FROM rust:1-bookworm AS program
WORKDIR /src
COPY . .
COPY --from=interface /src/dist dist
RUN cargo build --release --locked -p mountli && mkdir /empty

# Nothing but the program and the certificates of the world: no shell, and no user with special rights.
FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=program /src/target/release/mountli /usr/local/bin/mountli
COPY --from=program --chown=nonroot:nonroot /empty /data
COPY --from=program --chown=nonroot:nonroot /empty /key
ENV MOUNTLI_DIR=/data MOUNTLI_KEY_FILE=/key/vault.key
EXPOSE 8717
ENTRYPOINT ["mountli"]
# Inside a container, everybody who gets in comes through the port that you open. A proxy in front takes care of HTTPS.
CMD ["serve", "--no-folders", "--listen", "0.0.0.0:8717", "--proxy"]
