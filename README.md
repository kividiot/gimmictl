# gimmictl

An unofficial Linux command-line tool for GMMK keyboards. It currently supports the GMMK 3 HE and
PRO HE; other models are welcome. Not affiliated with, endorsed by or supported by Glorious.

The name is GMMK read aloud, "gimmick": an ingenious or novel device. Plus "ctl", because Linux.

Run `gimmictl` on its own for a terminal app with lighting, profiles, actuation and device information.
Nothing changes on the keyboard until you press Enter, or click Apply or Switch. To select text with
the mouse, hold Shift or start it with `--no-mouse`. In terminals with 24-bit color it also previews
the lighting, as an impression only; `a` stops the animation. Everything also works as a command:

    gimmictl info
    gimmictl examine
    gimmictl profile 2
    gimmictl save my-lights.txt
    gimmictl restore my-lights.txt
    gimmictl light --color ff8800
    gimmictl light breathing --color 3060ff --speed 30
    gimmictl actuation 1.5 --rapid-trigger 0.3
    gimmictl sleep 10
    gimmictl polling

Add `--dry-run` to any command that talks to the keyboard to print the bytes instead of sending
them, or `--verbose` to see what is exchanged, which helps in bug reports. `gimmictl models` and
`gimmictl effects` list what is supported.

## Status

Early. "Tried" means on one keyboard, a GMMK 3 HE 75% ISO (`342d:e3f3`).

| Command | Tried on a keyboard |
|---|---|
| `info` | Yes |
| `examine` | Yes |
| `profile` | Yes |
| Terminal app | Yes |
| `light` | Yes: 14 of the 19 effects seen so far, stored per profile. The side lights follow the keys and turn red with caps lock; their own setting is stored but has no visible effect |
| `save`, `restore` | Yes |
| `dump` | Yes. Its key tables (`e5`) only echo on RF firmware 100; 200 should answer |
| `sleep` | No: the keyboard answers but does not store the timer (main firmware 103, RF 100, LED 100) |
| `actuation` | Yes, with and without `--rapid-trigger`, judged by feel; stored per profile |
| `polling` | Showing the rate: yes. Setting it: no. On RF firmware 100 the keyboard accepted 1000 Hz and then stopped responding until it was replugged, so gimmictl only allows other rates than 8000 Hz from RF firmware 200, where it is untested. The terminal app has the same lock |

The other GMMK 3 HE and PRO HE models use the same protocol but are untested, so changing their
settings needs `--allow-untested`. Keyboards without HE use other protocols and are not supported yet.

`gimmictl examine` also recognizes the GMMK PRO, GMMK 2, GMMK 3, GMMK 3 PRO, Numpad, Eternal and GMBK.
It shows the model, USB version and interfaces from what Linux already knows. It never opens the
keyboard or sends anything to it, and it leaves out the serial number.

There are no firmware updates, calibration or factory reset. The keyboard stores settings in
flash. It can report its lighting, profile and actuation mode, but not everything else.

It can't report the actuation values, so gimmictl remembers what it last sent to each profile, in
`~/.local/share/gimmictl/actuation`. `gimmictl info` and the terminal app show this as set by
gimmictl. They can't see changes made by another program or a factory reset, and two keyboards of
the same model share the values.

Tried it on another model or firmware? Please
[report how it went](https://github.com/kividiot/gimmictl/issues/new?template=report.yml), also if
everything worked.

## Install

### Arch Linux

    git clone https://github.com/kividiot/gimmictl
    cd gimmictl/packaging/arch
    makepkg -si

Then replug the keyboard.

### Other distributions

You need a recent stable Rust.

    cargo build --release
    sudo install -m 0755 target/release/gimmictl /usr/local/bin/
    sudo install -m 0644 70-gimmictl.rules /etc/udev/rules.d/
    sudo udevadm control --reload-rules

Then replug the keyboard. The rule lets the logged-in user open the settings interface without
root. Interfaces that carry keystrokes stay root-only.

## Disclaimer

This is an unofficial project. Glorious, GMMK and Glorious CORE are names or trademarks of their
respective owner, and are used here only to say which keyboards the tool works with.

gimmictl changes settings stored in your keyboard, using commands worked out without the
manufacturer's help. It can overwrite settings that can't be read back or restored, and it might
not behave the same on models nobody has tested. Use it at your own risk. It comes without any
warranty, see [LICENSE](LICENSE).

## License

MIT, see [LICENSE](LICENSE). The protocol encoding is derived from
[inglorious-core-linux](https://github.com/tg5ee/inglorious-core-linux), also MIT, see
[its license](licenses/inglorious-core-linux.txt).
