# Instala Malus DE en una máquina virtual y comprueba lo que en NixOS es distinto: entrar desde
# su pantalla de inicio, que el compositor reconozca a sus componentes, bloquear y desbloquear
# (libpam) y autorizar como administrador (polkit).
{ pkgs, lib, ... }:
let
  password = "manzana";
in
{
  name = "malus-de";
  skipTypeCheck = true;

  nodes.machine =
    { config, ... }:
    {
      imports = [ ./module.nix ];
      services.desktopManager.malus.enable = true;
      services.displayManager.malus-greeter.enable = true;

      users.users.alicia = {
        isNormalUser = true;
        description = "Alicia";
        extraGroups = [ "wheel" ];
        inherit password;
      };

      # Suspender solo deja una marca: la máquina virtual no sabe volver.
      systemd.services.systemd-suspend.serviceConfig.ExecStart = [
        ""
        "${pkgs.coreutils}/bin/touch /run/suspendida"
      ];

      virtualisation = {
        memorySize = 4096;
        cores = 4;
        qemu.options = [ "-vga none -device virtio-gpu-pci" ];
      };
    };

  testScript = ''
    as_user = "sudo -u alicia env XDG_RUNTIME_DIR=/run/user/1000 "

    def in_session(cmd):
        """Ejecuta `cmd` con el entorno del shell de Malus en marcha."""
        env = "$(tr '\\0' '\\n' < /proc/$(pgrep -u alicia -x malus-de-shell | head -1)/environ | grep -E '^(PATH|XDG_|WAYLAND_DISPLAY|DBUS_|DISPLAY|GDK_|GSK_|GSETTINGS_|HOME|USER|LOGNAME|MALUS_)' | sed \"s/.*/'&'/\" | tr '\\n' ' ')"
        return "eval sudo -u alicia env -i " + env + " " + cmd

    def capture(name):
        """Varias seguidas, para ver a simple vista si algún fotograma sale a medio dibujar."""
        for i in range(5):
            machine.screenshot(f"{name}-{i}")

    log = "/home/alicia/.local/share/malus-de/session.log"

    with subtest("El sistema arranca hasta la pantalla de inicio de sesión"):
        machine.wait_for_unit("greetd.service")
        machine.wait_until_succeeds("pgrep -u greeter -f 'malus-de-session-lock --greeter'", timeout=90)
        machine.wait_until_succeeds("grep -a namespace=malus-greeter /var/cache/malus-de/greeter/greeter.log", timeout=60)
        machine.sleep(4)
        capture("1-greeter")
        print(machine.succeed("cat /var/cache/malus-de/greeter/greeter.log || true"))

    with subtest("Se entra con la contraseña y arranca la sesión"):
        machine.send_chars("${password}\n", delay=0.05)
        machine.wait_until_succeeds("pgrep -u alicia -f malus-de-compositor", timeout=60)
        machine.wait_until_succeeds("pgrep -u alicia -x malus-de-shell", timeout=60)
        machine.wait_until_succeeds("pgrep -u alicia -f malus-de-polkit-agent", timeout=60)
        machine.sleep(12)
        capture("2-escritorio")
        print(machine.succeed(f"cat {log}"))

    with subtest("PollenDrop no está en marcha hasta que se le llama"):
        machine.fail("pgrep -u alicia -x malus-de-link")
        machine.succeed(in_session("gdbus call --session --dest org.malus_de.Link --object-path /org/malus_de/Link --method org.malus_de.Link.GetAirDropMode"))

    with subtest("Los programas salen del paquete y los datos se encuentran"):
        for name in ["malus-de-compositor", "malus-de-shell", "malus-de-link"]:
            exe = machine.succeed(f"readlink /proc/$(pgrep -u alicia -f /{name} | head -1)/exe").strip()
            assert exe.startswith("/nix/store/") and exe.endswith("/bin/" + name), exe
        machine.succeed("test -f /home/alicia/.config/malus-de/wallpaper.webp")
        machine.wait_until_succeeds("test -w /home/alicia/.local/share/icons/Malus/actions", timeout=60)
        machine.fail(f"grep -E 'bwrap no está disponible|No se pudo iniciar malus-session.target' {log}")
        machine.succeed("systemctl --user -M alicia@ is-active malus-session.target")

    with subtest("Sin GPU, el compositor lo detecta y avisa a la sesión"):
        machine.succeed("test -e /run/user/1000/malus-de-software-rendering")
        machine.succeed(f"grep -a 'Sin aceleración 3D' {log}")

    with subtest("Una app abierta por D-Bus recibe el entorno de la sesión"):
        machine.succeed(in_session("gdbus call --session --dest org.freedesktop.impl.portal.desktop.malus --object-path /org/freedesktop/portal/desktop --method org.freedesktop.DBus.Peer.Ping"))
        machine.succeed("tr '\\0' '\\n' < /proc/$(pgrep -u alicia -f malus-de-portal | head -1)/environ | grep -q ^GDK_PIXBUF_MODULE_FILE=/nix/store")

    with subtest("Ajustes, Branches y Tienda se abren"):
        for app in ["settings", "branches", "store"]:
            machine.succeed(in_session(f"systemd-run --user --collect --unit=prueba-{app} --setenv=WAYLAND_DISPLAY malus-de-{app}"))
            machine.sleep(6)
            machine.succeed(f"systemctl --user -M alicia@ is-active prueba-{app}")
            capture(f"3-{app}")
            machine.execute(f"systemctl --user -M alicia@ stop prueba-{app}")

    with subtest("polkit autoriza con la contraseña"):
        machine.succeed("rm -f /root/autorizado")
        machine.succeed(in_session("systemd-run --user --collect --unit=prueba-pkexec pkexec touch /root/autorizado"))
        machine.wait_until_succeeds("pgrep -u alicia -f malus-de-polkit-dialog", timeout=30)
        machine.sleep(4)
        capture("4-polkit")
        machine.fail("test -e /root/autorizado")
        machine.send_chars("${password}\n", delay=0.05)
        machine.wait_for_file("/root/autorizado", timeout=30)

    def lock():
        machine.succeed(in_session("systemd-run --user --collect --unit=prueba-bloqueo malus-de-session-lock"))
        # Antes de estar en pantalla no recibe teclas, y la prueba pasaría sin probar nada.
        machine.wait_until_succeeds("journalctl -b _PID=$(pgrep -u alicia -f malus-de-session-lock | head -1) | grep 'Mostrando pantalla lock'", timeout=60)
        machine.sleep(6)

    with subtest("La pantalla se bloquea; solo la contraseña correcta la abre"):
        lock()
        capture("5-bloqueo")
        # Despertar con Intro o Espacio, y teclear sin esperar a la animación, no debe suspender.
        for key in ["ret", "spc"]:
            machine.send_key(key)
            machine.sleep(2)
            capture(f"5-campo-{key}")
            machine.fail("test -e /run/suspendida")
            machine.send_key("esc")
            machine.sleep(1)
        # La primera tecla solo muestra el campo: se comprueba «era».
        machine.send_chars("pera\n", delay=0.02)
        machine.sleep(5)
        machine.succeed("pgrep -u alicia -f malus-de-session-lock")
        machine.succeed("journalctl -b | grep 'pam_unix(malus-de:auth): authentication failure'")
        capture("6-incorrecta")
        machine.send_chars("${password}\n", delay=0.05)
        machine.wait_until_fails("pgrep -u alicia -f malus-de-session-lock", timeout=30)
        machine.sleep(2)
        capture("7-desbloqueada")
        machine.fail("test -e /run/suspendida")

    with subtest("Con Tab se llega a «Suspender»"):
        lock()
        machine.send_key("shift")
        machine.sleep(2)
        machine.send_key("tab")
        machine.send_key("tab")
        machine.sleep(1)
        capture("8-tab")
        machine.send_key("ret")
        machine.wait_for_file("/run/suspendida", timeout=20)

    # El nombre de proceso se corta a 15 letras, así que vale con el prefijo
    machine.fail("coredumpctl --no-legend list | grep malus-de")
  '';
}
