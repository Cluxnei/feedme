FROM rust:1.100-alpine AS build
RUN apk add --no-cache musl-dev
# A lighter build, for the CI of a pull request only (scripts/build-image-for-tests.sh). Nobody else sets them, and
# without a value they are not there: Cargo.toml's profile decides.
ARG CARGO_PROFILE_RELEASE_LTO CARGO_PROFILE_RELEASE_OPT_LEVEL
WORKDIR /src
# Dependencies first, on their own layer: they change far less often than the code.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo build --release --locked && rm -r src
COPY . .
RUN touch src/main.rs src/lib.rs && cargo build --release --locked && mkdir /data

# The binary is static and carries its assets and migrations: nothing else is needed.
FROM scratch
# The MCP Registry reads it, to know that who publishes server.json made this image too. The same name as there.
LABEL io.modelcontextprotocol.server.name="io.github.Cluxnei/feedme"
COPY --from=build /src/target/release/feedme /feedme
COPY --from=build --chown=65532:65532 /data /data
USER 65532:65532
ENV FEEDME_DB=/data/feedme.db FEEDME_LISTEN=0.0.0.0:3000
VOLUME /data
EXPOSE 3000
ENTRYPOINT ["/feedme"]
CMD ["serve"]
