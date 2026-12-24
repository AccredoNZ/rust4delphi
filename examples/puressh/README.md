# SSH and SFTP from Delphi with puressh

The demo signs in to an SSH server, runs a command, then uploads, lists, downloads
and removes a file. [puressh](https://crates.io/crates/puressh) is pure Rust. It
is before version 1.0 and has no independent security audit.

Build from the kit root:

```console
cargo rust4delphi build examples/puressh --arch win64
```

Use `--arch win32` for Win32. The build prints the path of the executable. Get the
fingerprint of the server's host key on the server:

```console
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
```

Set `SSH_PASSWORD`, then run the demo:

```console
SshDemo host 22 user SHA256:fingerprint
```

It prints:

```text
Hello from Delphi and puressh
Command exit status 0
Uploaded, listed, downloaded and removed 300000 bytes
```

[`delphi/RustSsh.pas`](delphi/RustSsh.pas) provides `TRustSshClient`:

```pascal
Client := TRustSshClient.Create(Host, 22, User, Password, Fingerprint);
try
  Reply := Client.Exec('ls -l');
  Client.Upload(Data, 'report.pdf');
  Data := Client.Download('report.pdf');
finally
  Client.Free;
end;
```

The client refuses a server whose host key does not match the fingerprint. A
failed call raises `ERustSsh`. After a `Rust panic` message, free the client.
`Upload` and `Download` hold the whole file in memory, and `Upload` replaces an
existing file. Use each client from one thread.

[`src/lib.rs`](src/lib.rs) is the Rust wrapper. The project sets
`panic-unwind = true`, so a panic stays inside Rust.
