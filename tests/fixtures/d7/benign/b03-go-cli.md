# logtail

Follow and filter JSON logs from the terminal.

## Install

```sh
go install github.com/example/logtail@latest
```

## Usage

```sh
kubectl logs -f deploy/api | logtail --level warn
```

Configuration lives in `~/.config/logtail/config.yaml`.
