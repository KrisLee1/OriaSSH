<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../assets/oriassh-logo-dark.svg">
    <img src="../assets/oriassh-logo.svg" alt="OriaSSH" width="440">
  </picture>
</p>

<h1 align="center">Ein SSH-Arbeitsbereich für die Serververwaltung</h1>

<p align="center">OriaSSH vereint SSH-Tunnel, entfernte Dienste, Terminals, Dateiübertragungen und Remotedesktops in einer grafischen Oberfläche.</p>

<p align="center">
  <a href="../../README.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.en.md">English</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · Deutsch · <a href="README.fr.md">Français</a> · <a href="README.ru.md">Русский</a>
</p>

**[Herunterladen und installieren](#herunterladen-und-installieren)** · [Schnellstart](#schnellstart) · [Vollständiges Benutzerhandbuch (vereinfachtes Chinesisch)](../USAGE.md) · [Onlinedemo (Chinesisch)](https://oriamade.com/zh-CN/oria-ssh#workspace)

## Funktionen

### OriaSSH mit einem lokalen Agenten bedienen

Bitten Sie einen lokalen Agenten wie Codex, einen Webdienst auf Ihrem Entwicklungsserver zu öffnen oder einen Terminalfehler zu erklären. Mit `oriassh` kann er im Rahmen seiner Berechtigungen Weiterleitungen einrichten, Dienste verwalten und Designs anpassen. Auf dem Zielrechner ist kein Agent erforderlich.

Nach der Installation zeigt `oriassh help` die verfügbaren Befehle. [Agent-CLI-Anleitung (Chinesisch)](../USAGE.md#使用本机-agent-cli)

### 🔗 SSH-Tunnel im Überblick

- Die Verbindungskarte zeigt, wie lokale Ports und SSH-Hosts verbunden sind. Starten oder stoppen Sie Regeln einzeln oder gemeinsam und verfolgen Sie Status, aktive Verbindungen und Datenverkehr.
- Übernehmen Sie Hosts aus Ihrer SSH-Konfiguration oder fügen Sie sie manuell hinzu. Passwörter, private Schlüssel, der SSH-Agent des Systems und Verbindungen über mehrere Zwischenstationen (ProxyJump) werden unterstützt.
- Mit einer gespeicherten Regel öffnen Sie interne Webseiten direkt aus der Karte oder verbinden Ihren Datenbankclient mit dem lokalen Port.

### ⚙️ Entfernte Dienste verwalten

- Speichern Sie Befehle zum Starten, Stoppen und Neustarten sowie für Status- und Protokollabfragen in einer Vorlage. Verknüpfen Sie diese mit einer Weiterleitung, um die Befehle im Dienstmenü auszuführen.
- Muss der Dienst zuerst starten, richten Sie einen Startbefehl und eine Zustandsprüfung ein. Beim Starten und Verbinden sehen Sie das Ergebnis jedes Schritts bis zum Tunnelaufbau.

### 💻 Lokale und SSH-Terminals

- Wechseln Sie über Tabs zwischen lokalen und entfernten Sitzungen. Nutzen Sie Eingabevorschläge, rufen Sie mit ↑ den Verlauf auf oder suchen Sie gespeicherte Befehle sitzungsübergreifend per Stichwort.
- Mit Umschalt+Eingabe bearbeiten Sie mehrzeilige Befehle. Beim Verzeichniswechsel bleibt Ihr Entwurf erhalten. Lange Ausgaben lassen sich einklappen und Befehle oder Ergebnisse separat kopieren.

### 📁 Dateien übertragen

- Öffnen Sie lokale und entfernte Verzeichnisse nebeneinander und ziehen Sie mehrere Dateien zum Hoch- oder Herunterladen ins andere Fensterfeld. Mit je einem SSH-Host pro Feld übertragen Sie Dateien zwischen Hosts.
- Verfolgen Sie den Fortschritt in der Warteschlange. Sie können Aufträge pausieren, fortsetzen oder abbrechen, Dateien in der Vorschau öffnen und Texte direkt bearbeiten.

### 🖥️ VNC-Remotedesktop

- Öffnen Sie den Desktop über eine VNC-Weiterleitung in einem eigenen Fenster. Die Verbindung läuft durch den SSH-Tunnel und unterstützt Vollbild, Zoom und eine gemeinsame Textzwischenablage in beide Richtungen.
- Öffnen Sie im Desktopfenster ein SSH-Terminal oder übertragen Sie Dateien per SFTP. Bereits eingereihte Übertragungen laufen nach dem Schließen des Fensters weiter.

## Herunterladen und installieren

Die Links zu den Installationspaketen für 2.2.0 werden mit der Veröffentlichung verfügbar. Bereits veröffentlichte Pakete finden Sie unter [Aktuelle öffentliche Version](https://github.com/KrisLee1/OriaSSH/releases/latest).

| Plattform | Installationspaket v2.2.0 | Installation |
| --- | --- | --- |
| macOS | [Apple Silicon](https://github.com/KrisLee1/OriaSSH/releases/download/v2.2.0/OriaSSH_2.2.0_aarch64.dmg) · [Intel](https://github.com/KrisLee1/OriaSSH/releases/download/v2.2.0/OriaSSH_2.2.0_x64.dmg) | Öffnen Sie das Image und ziehen Sie OriaSSH in den Ordner „Programme“. |
| Windows | [x64](https://github.com/KrisLee1/OriaSSH/releases/download/v2.2.0/OriaSSH_2.2.0_x64-setup.exe) · [ARM64](https://github.com/KrisLee1/OriaSSH/releases/download/v2.2.0/OriaSSH_2.2.0_arm64-setup.exe) | Führen Sie das Installationsprogramm aus und folgen Sie dem Assistenten. |

### Versionsverlauf

**v2.2.0** Dienstkarten werden pro Host verwaltet. Für einen Agenten lässt sich ein gemeinsamer Standard für Genehmigungen festlegen. Die CLI kann mit einer Anfrage eine Loopback-Weiterleitung starten und einen gespeicherten Dienst öffnen.

[Versionshinweise (Chinesisch)](../releases/v2.2.0.md) · [Alle Versionen](https://github.com/KrisLee1/OriaSSH/releases)

## Schnellstart

In diesem Beispiel läuft auf dem SSH-Server bereits ein Webdienst auf Port 3000.

1. Öffnen Sie OriaSSH und wählen Sie **Host hinzufügen**. Wählen Sie einen aus der SSH-Konfiguration gefundenen Host oder geben Sie seine Daten manuell ein. Die Hostsuche liest nur die Konfiguration und stellt keine automatische Verbindung her.
2. Klicken Sie auf **+** auf der Hostkarte und fügen Sie einen HTTP-Dienst mit Port `3000` hinzu. Ziehen Sie eine Verbindung zwischen der Dienstkarte und dem lokalen Computer, um eine lokale Weiterleitung (L) zu erstellen. Öffnen Sie die Einstellungen über die L-Markierung der Dienstkarte. Das Ziel ist `127.0.0.1:3000`, die feste lokale Listen-Adresse `127.0.0.1:13000`.
3. Speichern und starten Sie die Weiterleitung. Prüfen Sie bei Aufforderung den Fingerabdruck des Servers und melden Sie sich an. Sobald **Listener bereit** erscheint, öffnen Sie `http://127.0.0.1:13000` im lokalen Browser.

Beim nächsten Mal starten Sie die gespeicherte Regel. Lädt die Seite nicht, prüfen Sie, ob der Dienst auf dem Zielport läuft. [Fehlerhilfe (Chinesisch)](../USAGE.md#查看状态与排查问题)

### Weiterleitungsart wählen

| Art | Geeignet für | Zugriff auf den Dienst |
| --- | --- | --- |
| **L · Lokale Weiterleitung** | Von diesem Computer auf eine Web-App, Datenbank oder einen VNC-Dienst des Servers zugreifen | Einen lokalen Listen-Port verwenden, der über SSH zum entfernten Dienst führt |
| **R · Entfernte Weiterleitung** | Einem Server Zugriff auf einen Entwicklungsdienst dieses Computers geben | Einen Listen-Port auf dem Server verwenden, der über SSH zum lokalen Dienst führt |
| **D · Dynamische Weiterleitung** | Über einen SSH-Host mehrere interne Adressen erreichen | Separaten Proxy-Browser über das Menü öffnen oder einen anderen Client für lokales SOCKS5 konfigurieren |

Liegt bereits eine OriaSSH-Konfiguration vor, importieren und prüfen Sie diese unter **Einstellungen → Konfigurationsdateien** und ergänzen Ihre Authentifizierung. Importierte Dienstvorlagen müssen vor der Ausführung geprüft und freigegeben werden. Siehe [vorbereitete Konfiguration nutzen (Chinesisch)](../USAGE.md#使用现成配置).

## Bildschirmansichten

Die Screenshots zeigen Beispieldaten aus der interaktiven OriaSSH-Website-Demo im hellen und dunklen Design.

| <picture><source media="(prefers-color-scheme: dark)" srcset="../assets/screenshots/connection-map-dark.png"><img src="../assets/screenshots/connection-map-light.png" alt="Verbindungsübersicht"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="../assets/screenshots/terminal-dark.png"><img src="../assets/screenshots/terminal-light.png" alt="Geteiltes Terminal"></picture> |
| :---: | :---: |
| <picture><source media="(prefers-color-scheme: dark)" srcset="../assets/screenshots/files-dark.png"><img src="../assets/screenshots/files-light.png" alt="Dateiübertragungen"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="../assets/screenshots/vnc-dark.png"><img src="../assets/screenshots/vnc-light.png" alt="VNC-Remotedesktop"></picture> |

## Dokumentation und Support

[Vollständiges Benutzerhandbuch (vereinfachtes Chinesisch)](../USAGE.md) · [Fehlerhilfe (Chinesisch)](../USAGE.md#查看状态与排查问题) · [Entwicklerhandbuch (vereinfachtes Chinesisch)](../DEVELOPMENT.md) · [GitHub Issues](https://github.com/KrisLee1/OriaSSH/issues)

## Lizenz

Copyright (C) 2026 KrisLee.

OriaSSH steht unter der **GNU General Public License, ausschließlich Version 3 (GPL-3.0-only)**. Die vollständigen Bedingungen finden Sie in [LICENSE](../../LICENSE).

Die Software wird ohne Gewährleistung gemäß den Lizenzbedingungen bereitgestellt. Für Code, Abhängigkeiten und Ressourcen Dritter gelten weiterhin deren jeweilige Lizenzen und Hinweise. Beigefügte Lizenztexte stehen unter [docs/licenses](../licenses).
