
# Simple status monitor for swaybar on swaywm (Sway Window Manager)

This repository has a simple utility to dig some information from Linux system
and barf it out periodically so it will end up in status bar of Sway Window
Manager (swaywm)


### Buiding
After compiling the binary "gargo build -r"

### Installing / Setting up

edit .sway/config and add line ```status_command .sway/swaybar_status```

### example
./target/release/swaybar_status

The output is swaybar's JSON protocol, one line every 3 seconds. In the bar it looks like

```
CPU 47° | GPU 44° | RAM 44° 43° | SSD 41° 30° 32° | FAN 635 993 | 2w 5d 22h 4m (99.1%) | 0.57 (2/3305) | 97 ⚡ | 2024-02-20T16:16 (+02:00)
```

Temperatures and fans (rpm) come from /sys/class/hwmon. Highlighting:

- yellow: over 10° above, or for fans over 30% off, the average of about the last
  hour. Starts after 5 minutes.
- red: within 5° of the hardware limit (95° if the sensor has none), or a fan
  that was spinning has stopped.

Left-click a sensor group to get a notification with the device name, average and
red limit of each value. Needs a notification daemon such as mako or dunst.
