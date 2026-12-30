#!/usr/bin/env python3
"""Pone en los temas `Malus` y `Malus-Dark` los glifos de Phosphor Icons.

Uso: scripts/phosphor-icons.py <carpeta «assets» de @phosphor-icons/core 2.1.1>

`MAP` dice qué dibujo lleva cada icono `-symbolic`: `dibujo: icono icono…`. El dibujo es el de trazo
`bold`; con `dibujo/fill`, el relleno, con `dibujo/regular`, el fino, y con `dibujo/light`, el más fino. Se sustituye en todas las carpetas `symbolic` donde esté el icono;
si no está en ninguna, se crea en la que indique `context`.

Después quita de Colloid las copias de esos glifos fuera de `symbolic` (`22`, `scalable`…): GTK las prefiere,
y a 18 px salía la de 22 de Colloid en vez de la de Phosphor.

No toca los de la señal del Wi-Fi (`network-wireless-signal-*` y similares), que son dibujos de Phosphor
adaptados a cada estado.
"""

import os
import re
import sys
from pathlib import Path

MAP = """
square-split-horizontal: view-column
slideshow: view-gallery
squares-four: view-app-grid emoji-symbols focus-windows preferences-desktop-apps start-here
sort-ascending: view-sort-ascending view-sort-ascending-rtl
sort-descending: view-sort-descending view-sort-descending-rtl
list-bullets: view-list-rtl view-list-bullet view-list-bullet-rtl
list-numbers: view-list-ordered view-list-ordered-rtl
cards: view-paged-rtl
rows: view-continuous
text-align-justify: format-justify-fill
text-align-left: format-justify-left
text-align-center: format-justify-center
text-align-right: format-justify-right
arrow-elbow-down-left: view-wrapped view-wrapped-rtl
flip-horizontal: view-mirror object-flip-horizontal
flip-vertical: object-flip-vertical
push-pin: view-pin
eye: view-reveal
eye-slash: view-conceal user-invisible user-not-tracked
corners-out: view-fullscreen window-maximize zoom-fit-best
corners-in: view-restore window-restore
minus: list-remove window-minimize value-decrease
plus: list-add value-increase
dots-three: view-more-horizontal content-loading
list: open-menu
list-dashes: list-drag-handle
trash-simple: list-remove-all
folder-plus: folder-new folder-drag-accept
folder-open: document-open folder-visiting inode-directory system-file-manager
folder-user: preferences-system-parental-controls
folder-star: folder-saved-search
cloud: folder-remote
file: x-office-document application-x-sharedlib
file-plus: document-new
file-text: document-page-setup document-properties
file-magnifying-glass: document-print-preview
presentation-chart: x-office-presentation
table: x-office-spreadsheet
pencil-simple: document-edit text-editor accessories-text-editor
floppy-disk: document-save media-floppy
floppy-disk-back: document-save-as
clock-counter-clockwise: document-revert document-revert-rtl emoji-recent
printer: document-print printer printer-printing printer-network
printer/fill: printer-error printer-warning
scissors: edit-cut
copy: edit-copy
clipboard-text: edit-paste
trash: edit-delete user-trash-full
backspace: edit-clear edit-clear-rtl
broom: edit-clear-all
magnifying-glass: edit-find search preferences-system-search
swap: edit-find-replace
cursor-text: insert-text
cursor-click: edit-select
arrow-u-up-left: edit-undo
arrow-u-up-right: edit-redo
paragraph: format-text-direction format-text-direction-ltr format-text-direction-rtl
text-b: format-text-bold
text-italic: format-text-italic
text-underline: format-text-underline
text-strikethrough: format-text-strikethrough
text-t: format-text-plaintext
text-aa: format-text-rich font-x-generic font-select preferences-desktop-font
text-indent: format-indent-more format-indent-more-rtl
text-outdent: format-indent-less format-indent-less-rtl
image: insert-image image-x-generic preferences-desktop-wallpaper image-loading
image-broken: image-missing
link: insert-link
shapes: insert-object x-office-drawing emoji-objects
caret-down: pan-down go-down
caret-up: pan-up go-up
caret-left: pan-start
caret-line-up: go-top
caret-line-down: go-bottom
caret-line-left: go-first selection-start
caret-line-right: go-last selection-end
arrow-bend-down-right: go-jump go-jump-rtl
house: go-home
arrow-counter-clockwise: object-rotate-left
arrow-clockwise: object-rotate-right system-reboot
device-rotate: rotation-allowed
lock-simple: rotation-locked
rectangle: orientation-landscape orientation-landscape-inverse
device-mobile: orientation-portrait-left orientation-portrait-right phone-apple-iphone multimedia-player-apple-ipod-touch multimedia-player pda
magnifying-glass-plus: zoom-in
magnifying-glass-minus: zoom-out
frame-corners: zoom-original
prohibit: action-unavailable mail-mark-junk
x-circle: dialog-error process-stop
warning: dialog-warning network-error
question: dialog-question help-browser help-contents help-faq system-help
key: dialog-password workspacelistentryicon-key
warning-circle: emblem-important computer-fail software-update-urgent mail-mark-important weather-severe-alert security-low
check-circle: emblem-ok user-available error-correct mail-mark-notjunk
heart: emblem-favorite emote-love
share-network: emblem-shared share preferences-system-sharing
arrows-clockwise: emblem-synchronizing mail-send-receive
gear: emblem-system preferences-system applications-system preferences-other
star: non-starred star-new
star/fill: starred
star-half: semi-starred semi-starred-rtl
seal-check: application-certificate
puzzle-piece: application-x-addon
app-window: application-x-executable window-new
cpu: computer-chip application-x-firmware
cube: application-x-appliance
rss: application-rss+xml
sign-out: application-exit application-exit-rtl system-log-out system-log-out-rtl
book-open: accessories-dictionary
book-bookmark: address-book-new x-office-address-book
globe-simple: accessories-character-map
wrench: applications-engineering applications-utilities
paint-brush: applications-graphics preferences-desktop-appearance
briefcase: applications-office
game-controller: applications-games input-gaming
play-circle: applications-multimedia
flask: applications-science
alarm: alarm appointment-soon
calendar-plus: appointment-new
calendar-x: appointment-missed task-past-due
calendar-check: task-due
calendar-blank: x-office-calendar
clock: preferences-system-time document-open-recent
plug: ac-adapter
battery-charging: charging plugged-in
usb: drive-harddisk-usb media-removable drive-removable-media
hard-drive: drive-harddisk-solidstate drive-harddisk-system drive-harddisk-ieee1394
hard-drives: drive-multidisk network-server
disc: drive-optical media-optical media-optical-bd media-optical-cd media-optical-cd-audio media-optical-dvd
cassette-tape: media-tape
sim-card: media-flash auth-sim auth-sim-missing auth-sim-locked
file-zip: media-zip
package: package-x-generic
eject: media-eject
stop/fill: media-playback-stop
rewind/fill: media-seek-backward
fast-forward/fill: media-seek-forward
repeat: media-playlist-repeat
repeat-once: media-playlist-repeat-song
shuffle: media-playlist-shuffle
arrow-right: media-playlist-consecutive
subtitles: media-view-subtitles
speaker-high: audio-volume-high-rtl audio-volume-overamplified audio-volume-overamplified-rtl multimedia-volume-control audio-speakers-rtl
speaker-low: audio-volume-low-rtl audio-volume-medium-rtl
speaker-x: audio-volume-muted-rtl
headphones: audio-headphones
microphone: audio-input-microphone microphone-sensitivity-high microphone-sensitivity-medium microphone-sensitivity-low
microphone-slash: microphone-disabled microphone-hardware-disabled microphone-sensitivity-muted
webcam: camera-web
webcam-slash: camera-disabled camera-hardware-disabled
camera-rotate: camera-switch
camera: applets-screenshooter
bluetooth: bluetooth
bluetooth-connected: bluetooth-acquiring
bluetooth-x: bluetooth-disconnected
bluetooth-slash: bluetooth-hardware-disabled
desktop-tower: computer
device-tablet: computer-apple-ipad tablet
pen-nib: input-tablet
monitor: preferences-desktop-display video-single-display preferences-desktop-screensaver
monitor-play: preferences-desktop-remote-desktop
devices: video-joined-displays preferences-system-devices
projector-screen: display-projector
screencast: screen-shared
television: tv
keyboard: preferences-desktop-keyboard
sun-horizon: keyboard-brightness daytime-sunset
command: preferences-desktop-keyboard-shortcuts
numpad: input-dialpad
hand-tap: input-touchpad
hand: touch-disabled touchpad-disabled
scan: scanner
qr-code: qrscanner
fingerprint: auth-fingerprint
identification-card: auth-smartcard
user-focus: auth-face
lightning: thunderbolt thunderbolt-acquiring
battery-plus: uninterruptible-power-supply battery-action
eyedropper: color-select colorimeter-colorhug
palette: preferences-color
lock: changes-prevent system-lock-screen
lock-open: changes-allow channel-insecure
shield-check: security-high
shield: security-medium security-medium-rtl
hand-palm: preferences-system-privacy
bell: preferences-system-notifications
bell-slash: notifications-disabled
translate: preferences-desktop-locale
person-arms-spread: preferences-desktop-accessibility
squares-four: preferences-desktop-multitasking
info: preferences-system-details user-info focus-top-bar
info/regular: info-button
network: network-wired network-idle network-wired-acquiring preferences-system-network
network-x: network-wired-disconnected network-offline network-no-route network-wired-no-route
globe: web-browser preferences-system-network-proxy
shield-chevron: network-vpn network-vpn-acquiring
shield-slash: network-vpn-disabled network-vpn-disconnected network-vpn-no-route
arrow-down: network-receive
arrow-up: network-transmit
arrows-down-up: network-transmit-receive
wifi-high: network-wireless network-wireless-connected
wifi-slash: network-wireless-disabled network-wireless-hardware-disabled
lock-key: network-wireless-encrypted
cell-signal-full: network-cellular network-cellular-connected network-cellular-signal-excellent network-cellular-signal-excellent-rtl network-cellular-2g network-cellular-3g network-cellular-4g network-cellular-5g network-cellular-edge network-cellular-gprs network-cellular-hspa
cell-signal-high: network-cellular-signal-good network-cellular-signal-good-rtl
cell-signal-medium: network-cellular-signal-ok network-cellular-signal-ok-rtl
cell-signal-low: network-cellular-signal-weak network-cellular-signal-weak-rtl
cell-signal-none: network-cellular-signal-none network-cellular-signal-none-rtl network-cellular-acquiring network-cellular-acquiring-rtl
cell-signal-slash: network-cellular-disabled network-cellular-disabled-rtl network-cellular-hardware-disabled network-cellular-hardware-disabled-rtl
cell-signal-x: network-cellular-offline network-cellular-offline-rtl network-cellular-no-route network-cellular-no-route-rtl
broadcast: modem
airplane-tilt: airplane-mode
airplane: airplane-mode-disabled emoji-travel
gps-fix: find-location location-services-active
gps-slash: location-services-disabled
map-pin: mark-location
moon: dark-mode night-light-disabled user-idle weather-clear-night
cloud-moon: weather-few-clouds-night
sun: weather-clear daytime-sunrise
cloud-sun: weather-few-clouds
cloud: weather-overcast
cloud-fog: weather-fog
cloud-rain: weather-showers weather-showers-scattered
cloud-snow: weather-snow
cloud-lightning: weather-storm
tornado: weather-tornado
wind: weather-windy
power: system-shutdown
play: system-run
user-switch: system-switch-user system-switch-user-rtl
users: system-users emoji-people
user-plus: contact-new
user-circle: goa-panel
user-circle-minus: user-away user-offline user-status-pending
minus-circle: user-busy
bookmark-simple: user-bookmarks bookmark-new
tag: tag
tabs: tab-new
download-simple: software-update-available
export: send-to
paper-plane-tilt: mail-send
envelope-simple: mail-unread
envelope-simple-open: mail-read
note-pencil: mail-message-new chat-message-new
paperclip: mail-attachment
arrow-bend-up-left: mail-replied mail-replied-rtl mail-reply-sender
arrow-bend-double-up-left: mail-reply-all mail-reply-all-rtl
arrow-bend-up-right: mail-forward
chat-circle: chat
phone: call-start phone-old
phone-disconnect: call-stop
phone-incoming: call-incoming
phone-outgoing: call-outgoing
phone-x: call-missed
sidebar: sidebar-show
app-store-logo: system-software-install
film-strip: video-x-generic
pulse: utilities-system-monitor
battery-high: gnome-power-manager
selection: selection-mode
stack: focus-legacy-systray
text-aa: tools-check-spelling
check-square/fill: checkbox-checked
minus-square/fill: checkbox-mixed
square: checkbox
radio-button/fill: radio-checked
minus-circle/fill: radio-mixed
circle: radio
soccer-ball: emoji-activities
hand-waving: emoji-body
flag: emoji-flags
fork-knife: emoji-food
flower: emoji-nature
smiley: face-smile face-angel face-smile-big face-laugh face-glasses face-cool face-kiss face-monkey face-raspberry
smiley-wink: face-wink face-smirk
smiley-meh: face-plain face-shutmouth face-uncertain face-tired face-yawn
smiley-sad: face-sad face-crying
smiley-angry: face-angry face-devilish
smiley-nervous: face-worried face-embarrassed face-confused face-surprise
smiley-x-eyes: face-sick
battery-warning: battery-caution battery-missing
battery-empty: battery-empty battery-level-0
battery-low: battery-low battery-level-10 battery-level-20 battery-level-30
battery-medium: battery-level-40 battery-level-50 battery-level-60
battery-high: battery-good battery-level-70 battery-level-80 battery-level-90
battery-full: battery battery-full battery-level-100
battery-charging: battery-caution-charging battery-empty-charging battery-low-charging battery-good-charging battery-full-charging battery-full-charged battery-level-100-charged
folder/fill: sharing-files
music-notes/fill: sharing-media
screencast/fill: sharing-screen
arrow-circle-down: sharing-cache
printer/fill: sharing-printers
binoculars/fill: sharing-remote-management
terminal-window/fill: sharing-remote-login
scroll/fill: sharing-remote-scripts
user/fill: sharing-user
users/fill: sharing-group
users-three/fill: sharing-everyone
star: store-discover
paint-brush-broad: store-create
paper-plane-tilt: store-work
rocket-launch: store-play
hammer: store-develop
squares-four: store-categories
download-simple: store-updates
storefront: store-front
cloud-arrow-down: store-cloud
seal-check: store-verified
check-circle/light: store-done
music-notes: store-audio
film-strip: store-video
book-open: store-education
flask: store-science
globe-hemisphere-west: store-internet
chats-circle: store-chat
code: store-code
image: store-image
briefcase: store-office
gear-six: store-system
wrench: store-utility
heartbeat: store-health
chart-line-up: store-finance
game-controller: store-game
shield-check: store-safe
shield-warning: store-unsafe
package: store-package
hard-drives: store-source
baby: store-age
scales: store-license
clock-counter-clockwise: store-history
translate: store-language
puzzle-piece: store-addon
compass: store-site
question: store-support
note-pencil: store-write
user-square: store-developer
hand-heart: store-donate
export: store-share
warning: store-report
arrow-square-out: store-perm-escape
broadcast: store-perm-bus
folders: store-perm-files
folder: store-perm-folders
plugs: store-perm-devices
monitor: store-perm-x11
globe: store-perm-network
key: store-perm-secrets
speaker-high: store-perm-audio
shield-check: store-perm-sandboxed
cube: store-perm-system-package
square-half/fill+x: menu-window-left
square-half/fill: menu-window-right
square-half-bottom/fill+y: menu-window-top
square-half-bottom/fill: menu-window-bottom
picture-in-picture+xy: menu-window-top-left
picture-in-picture+y: menu-window-top-right
picture-in-picture+x: menu-window-bottom-left
picture-in-picture: menu-window-bottom-right
square-split-horizontal: menu-window-columns
square-split-vertical: menu-window-rows
grid-four: menu-window-quarters
frame-corners: menu-window-move
app-window: menu-window
textbox: menu-autofill
lightbulb: menu-tips
handshake: menu-privacy
highlighter: preview-highlight
selection-background: preview-remove-background
arrow-counter-clockwise: preview-rotate-left
arrow-clockwise: preview-rotate-right
textbox: preview-form
pencil-circle: preview-markup
info: preview-inspector
export: preview-share
magnifying-glass-plus: preview-zoom-in
magnifying-glass-minus: preview-zoom-out
magnifying-glass: preview-zoom-actual
arrows-in-line-horizontal: preview-zoom-fit
cursor-text: preview-text-select
selection: preview-rect-select
magic-wand: preview-auto-select
marker-circle: preview-redact
scribble-loop: preview-sketch
pencil-simple-line: preview-draw
shapes: preview-shapes
text-t: preview-text
signature: preview-signature
note: preview-note
line-segments: preview-border
square: preview-stroke
paint-bucket: preview-fill
text-aa: preview-font
crop: preview-crop
sliders-horizontal: preview-adjust
resize: preview-resize
sidebar-simple: preview-sidebar
images-square: preview-thumbnails
list-bullets: preview-outline
highlighter-circle: preview-notes
bookmark-simple: preview-bookmark
bookmark-simple/fill: preview-bookmark-on
squares-four: preview-contact-sheet
file: preview-document
tag: preview-keywords
pencil-simple: preview-annotations
rectangle: preview-rectangle
square: preview-rounded
circle: preview-oval
line-segment: preview-line
arrow-up-right: preview-arrow
hexagon: preview-polygon
star: preview-star
chat-centered: preview-bubble
selection-inverse: preview-mask
magnifying-glass: preview-loupe
caret-up: preview-previous
caret-down: preview-next
caret-left: preview-back
caret-right: preview-forward
slideshow: preview-slideshow
printer: preview-print
hash: preview-page
cube: preview-model
arrows-out-cardinal: preview-move
play: preview-play
pause: preview-pause
file-plus: preview-add
drop-half-bottom: preview-shadow
hourglass/fill: hourglass
squares-four/fill: screentime-apps
seal-check/fill: screentime-always
calendar-blank/fill: screentime-schedule
prohibit: screentime-content
lock-simple/fill: screentime-passcode
cards-three/fill: screentime-all
film-strip/fill: screentime-entertainment
game-controller/fill: screentime-games
chats-circle/fill: screentime-social
note-pencil: notes-new
text-aa: notes-format
list-checks: notes-checklist
table: notes-table
paperclip: notes-attach
pencil-circle: notes-draw
sparkle: notes-write
export: notes-share
dots-three: notes-more
magnifying-glass: notes-search
folder: notes-folder
folder-star: notes-smart-folder
folder-plus: notes-new-folder
trash: notes-trash
sidebar-simple: notes-sidebar
squares-four: notes-gallery
list-bullets: notes-list
push-pin/fill: notes-pinned
lock-simple/fill: notes-locked
lock-simple-open: notes-unlocked
highlighter: notes-highlight
text-b: notes-bold
text-italic: notes-italic
text-underline: notes-underline
text-strikethrough: notes-strike
image: notes-image
microphone: notes-record
file: notes-file
selection: notes-select
shapes: notes-shapes
textbox: notes-textbox
signature: notes-signature
play/fill: notes-play
pause/fill: notes-pause
stop/fill: notes-stop
caret-left: notes-previous
caret-right: notes-next
shapes/fill: screentime-custom
game-controller/fill: focus-gaming
book-open/fill: focus-reading
user/fill: focus-personal
bed/fill: focus-sleep
briefcase/fill: focus-work
barbell/fill: focus-fitness
pencil/fill: focus-custom
star/fill: focus-star
heart/fill: focus-heart
house/fill: focus-home
graduation-cap/fill: focus-study
code/fill: focus-code
music-notes/fill: focus-music
paint-brush/fill: focus-paint
camera/fill: focus-camera
coffee/fill: focus-coffee
fork-knife/fill: focus-food
airplane/fill: focus-travel
car/fill: focus-drive
leaf/fill: focus-calm
users/fill: focus-people
lightning/fill: focus-energy
clock/fill: focus-time
map-pin/fill: focus-place
app-window/fill: focus-app
sparkle/fill: focus-smart
circle-half/fill: focus-look
battery-low/fill: focus-power
bell-slash/fill: focus-badges
lock-simple/fill: focus-lock
"""

# Un dibujo puede ir reflejado: `+x` (de izquierda a derecha), `+y` (de arriba abajo) o `+xy`.
FLIPS = {"x": "matrix(-1 0 0 1 256 0)", "y": "matrix(1 0 0 -1 0 256)", "xy": "matrix(-1 0 0 -1 256 256)"}


def table():
    icons = {}
    for line in MAP.strip().splitlines():
        drawing, names = line.split(":")
        for name in names.split():
            icons[name] = drawing
    for level in range(0, 101, 10):
        for state in ("charging", "plugged-in"):
            icons[f"battery-level-{level}-{state}"] = "battery-charging"
    return icons


def context(name):
    if name.startswith(("battery", "charging", "plugged")):
        return "status"
    return "emblems" if name.startswith(("face-", "emote-")) else "actions"


def drop_other_copies(themes):
    """Quita de las demás carpetas de Colloid los glifos que en `Malus` son de Phosphor."""
    phosphor = {
        f.name
        for f in (themes / "Malus").glob("*/symbolic/*-symbolic.svg")
        if f.exists() and 'viewBox="0 0 256 256"' in f.read_text()
    }
    dropped = 0
    for theme in ("Colloid-Light", "Colloid-Dark"):
        files = [f for f in (themes / theme).glob("*/*/*") if "@" not in f.parts[-3]]
        gone = {f for f in files if f.name in phosphor and f.parent.name != "symbolic"}
        # Otros iconos pueden ser enlaces a uno de estos: se quedan con el dibujo.
        for link in files:
            if link in gone or not link.is_symlink():
                continue
            step = link
            while step.is_symlink() and step not in gone:
                step = Path(os.path.normpath(step.parent / os.readlink(step)))
            if step in gone and link.exists():
                text = link.read_text()
                link.unlink()
                link.write_text(text)
        for f in gone:
            f.unlink()
        dropped += len(gone)
    return dropped


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    source = Path(sys.argv[1])
    themes = Path(__file__).resolve().parent.parent / "assets/icons"
    svg = {}
    for name, drawing in table().items():
        drawing, _, flip = drawing.partition("+")
        drawing, _, weight = drawing.partition("/")
        weight = weight or "bold"
        file = drawing if weight == "regular" else f"{drawing}-{weight}"
        text = (source / weight / f"{file}.svg").read_text()
        if flip:
            text = re.sub(r"(<svg[^>]*>)(.*)(</svg>)", rf'\1<g transform="{FLIPS[flip]}">\2</g>\3', text, flags=re.S)
        svg[name] = re.sub(r"^<svg xmlns=\"[^\"]+\"", r'\g<0> width="16" height="16"', text).strip() + "\n"
    written = 0
    for theme in ("Malus", "Malus-Dark"):
        for name, text in svg.items():
            file = f"{name}-symbolic.svg"
            # Las carpetas `@2x` y `@3x` son enlaces a las normales.
            places = [d for d in (themes / theme).glob("*/symbolic") if "@" not in d.parent.name]
            places = [d for d in places if (d / file).is_symlink() or (d / file).exists()]
            for folder in places or [themes / theme / context(name) / "symbolic"]:
                # Suele ser un enlace a Colloid: se quita antes para no escribir en su archivo.
                (folder / file).unlink(missing_ok=True)
                (folder / file).write_text(text)
                written += 1
    dropped = drop_other_copies(themes)
    print(f"{len(svg)} iconos, {written} archivos; {dropped} copias de Colloid quitadas")


if __name__ == "__main__":
    main()
