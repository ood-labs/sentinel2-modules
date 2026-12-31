# A stand-in lighting desk for CITP

This program speaks CITP to a media server as a lighting desk would, so you can try a change to
[CITP Server](../../modules/citp-server) without a desk. It needs Python 3.8 or later and nothing else. It stays on your
computer: it opens every connection on 127.0.0.1 and refuses any other address.

In Sentinel 2, set CITP Server's **Network** to this computer alone, 127.0.0.1, and turn on **Serve**. Read the address its
Status shows as Listening. Then, in the repository's folder:

```sh
python tools/citp-desk/desk.py --interface 127.0.0.1 --msex 1.2 --server 127.0.0.1:<port> --out desk-1
```

On macOS and Linux the program is usually called `python3`.

`desk-1/heard.json` holds each message it heard with every field by name, and `noted`, what it found against CITP's text. The
pictures lie beside it, so you can look at them. `--msex` takes `1.0`, `1.1` and `1.2`. `--rude all` misbehaves in many ways, one
after another, and checks after each that a well-behaved desk is still answered.

It passes no verdict, and it isn't a real desk. It was written from CITP's text alone, by someone who didn't write CITP Server.
Where that text can be read in two ways, [READINGS.txt](READINGS.txt) says which was taken. A real desk may have taken the other.
