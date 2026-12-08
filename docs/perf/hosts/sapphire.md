# Performance host: sapphire (Linux)

Recorded 2026-12-08T12:03:35+07:00 by `tools/perf/host-inventory.sh`. Machine-readable copy: `sapphire.json`.
Calibration: **uncalibrated**. No measurement tooling calibration, presentation traces or A/V loopback capture are bound to this host; its harness results are observations.

## Hardware

| Item | Value |
| --- | --- |
| CPU | AMD Ryzen 5 5600 6-Core Processor |
| Cores / threads | 6 physical / 12 logical (2 per core); max 4470.5078 MHz; boost enabled; L3 32 MiB (1 instance) |
| RAM | 31.25 GiB (swap 39.26 GiB); module speed and layout need root (dmidecode); not read |
| Storage (repository) | nvme0n1 HS-SSD-FUTURE 1024G nvme via /dev/mapper/root (btrfs) |
| Storage (build tree) | nvme0n1 HS-SSD-FUTURE 1024G nvme via /dev/mapper/root (btrfs) |
| Other disks | sda ST6000VX0003-1ZH110 5.5T HDD; sdb WDC WD5000AAKX-001CA0 465.8G HDD; zram0  8G SSD; nvme1n1 Seagate BarraCuda 510 SSD ZP250CM30001 232.9G SSD; nvme0n1 HS-SSD-FUTURE 1024G 953.9G SSD |
| GPU | 08:00.0 VGA compatible controller [0300]: NVIDIA Corporation GP104 [GeForce GTX 1070 Ti] [10de:1b82] (rev a1) [driver nvidia] |
| GPU driver | NVIDIA GeForce GTX 1070 Ti, 580.196.11, 8192 MiB, 180.00 W |
| OpenGL | NVIDIA GeForce GTX 1070 Ti/PCIe/SSE2, 4.6.0 NVIDIA 580.196.11 |
| Vulkan devices | NVIDIA GeForce GTX 1070 Ti |
| Displays | HDMI-A-1 AOC 22E1W 1920x1080 @ 60.00000 Hz, scale 1 |

## Software

| Item | Value |
| --- | --- |
| OS | Omarchy (build 4.6.0.r8857.gc82aef5), kernel 7.3.6-11-omarchy x86_64 |
| Session | wayland on Hyprland; compositor Hyprland v0.57.2 |
| Qt graphics | platform wayland;xcb; scene graph opengl (Qt default on Linux) |
| Audio server | PulseAudio (on PipeWire 1.6.12); default sink `alsa_output.pci-0000_08_00.1.hdmi-stereo` |
| Audio sinks | HyperX Cloud III Analog Stereo (s24le 2ch 48000Hz); AOC 22E1W (HDA NVidia) (s32le 2ch 48000Hz); Starship/Matisse HD Audio Controller Digital Stereo (IEC958) (s32le 2ch 48000Hz) |
| Editor output | PortAudio, ALSA host API (the Linux build links libasound only) |
| General player | Qt Multimedia (FFmpeg backend; PipeWire or PulseAudio audio sink) |
| Power | profile performance; amd-pstate-epp (active); governors performance x12; EPP performance; boost 1; no battery or mains supply reported: a desktop on mains power |
| CPU temperature at inventory | +48.0°C |

## Pinned build

| Item | Value |
| --- | --- |
| Git revision | `9cbfc03f74ad1ae152414639f9a6d06341c76d20` in `/home/altq/.t3/worktrees/hikari/w10-ph-1675-0dee642fe95144bc` (2 modified tracked files when recorded; HEAD committed 2026-12-08T10:06:49+07:00) |
| Binaries built | hikarisub 2026-12-08T11:15:42+07:00; media helper 2026-12-08T11:00:00+07:00; hikari_core_perf 2026-12-08T11:16:10+07:00; hikari_ui_perf 2026-12-08T11:16:10+07:00 |
| Commits newer than the oldest binary | none: the binaries are at or after the revision |
| Build tree | `out/build/ph` (Release) |
| Compiler | /usr/bin/g++ = GCC 16.2.1 20260810 |
| Qt | 6.12.1; Qt Multimedia FFmpeg: libavcodec.so.63.1.102,libavformat.so.63.1.102,libavutil.so.61.1.102 |
| FFmpeg (FFMS2 helper) | not recorded |
| FFMS2 | not recorded |
| libass | not recorded (FreeType not recorded, HarfBuzz not recorded, FriBidi not recorded, Fontconfig not recorded) |
| PortAudio | not recorded |
| Perf harness fingerprint | `AMD Ryzen 5 5600 6-Core Processor|12|Linux 7.3.6-11-omarchy|gcc 16.2.1 20260810` |

## Against the reference class

The accepted class is four physical cores, 8 GiB RAM, SSD, integrated graphics and a 60 Hz display (docs/performance.md).

| Item | Class | This host | Matches |
| --- | --- | --- | --- |
| physicalCores | 4 | 6 | **no** |
| ramGiB | 8 | 31.25 | **no** |
| ssd | true | true | yes |
| integratedGraphics | true | false | **no** |
| refresh60Hz | 60 | 60 | yes |
