<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../assets/oriassh-logo-dark.svg">
    <img src="../assets/oriassh-logo.svg" alt="OriaSSH" width="440">
  </picture>
</p>

<h1 align="center">Un espace de travail SSH pour administrer vos serveurs</h1>

<p align="center">OriaSSH réunit tunnels SSH, services distants, terminaux, transferts de fichiers et bureaux distants dans une même interface.</p>

<p align="center">
  <a href="../../README.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.en.md">English</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a> · <a href="README.de.md">Deutsch</a> · Français · <a href="README.ru.md">Русский</a>
</p>

**[Télécharger et installer](#télécharger-et-installer)** · [Prise en main](#prise-en-main) · [Guide utilisateur complet (chinois simplifié)](../USAGE.md) · [Démo en ligne (chinois)](https://oriamade.com/zh-CN/oria-ssh#workspace)

## Fonctionnalités

### Piloter OriaSSH avec un agent local

Demandez à un agent local comme Codex d’ouvrir un service web sur votre serveur de développement ou d’expliquer une erreur du terminal. Avec `oriassh`, il peut configurer les redirections, gérer les services et personnaliser les thèmes selon les droits accordés. Aucun agent à installer sur le serveur distant.

Après installation, exécutez `oriassh help` pour consulter les commandes. [Guide de la CLI pour les agents (chinois)](../USAGE.md#使用本机-agent-cli)

### 🔗 Gestion visuelle des tunnels

- La carte montre comment les ports locaux sont reliés aux hôtes SSH. Démarrez ou arrêtez les règles une à une ou par lots et suivez leur état, les connexions actives et le trafic.
- Sélectionnez un hôte dans votre configuration SSH ou ajoutez-le manuellement. Utilisez un mot de passe, une clé privée ou l’agent SSH du système, y compris avec plusieurs hôtes de rebond (ProxyJump).
- Enregistrez une règle pour rouvrir un site interne depuis la carte ou connecter votre client de base de données au port local.

### ⚙️ Services distants

- Enregistrez dans un modèle les commandes de démarrage, d’arrêt, de redémarrage, de consultation de l’état et des journaux. Associez-le à une redirection pour lancer ces actions depuis le menu du service.
- Si le service doit d’abord démarrer, configurez sa commande de démarrage et son contrôle de disponibilité. Suivez le résultat de la commande, du contrôle et de la connexion au tunnel.

### 💻 Terminaux locaux et SSH

- Passez d’une session locale à une session distante grâce aux onglets. Utilisez les suggestions de saisie, appuyez sur ↑ pour retrouver l’historique ou rappelez une commande enregistrée par mot-clé dans toute session.
- Éditez plusieurs lignes avec Maj+Entrée et conservez votre saisie en changeant de répertoire. Repliez les sorties longues et copiez séparément une commande ou son résultat.

### 📁 Transferts de fichiers

- Parcourez les répertoires côte à côte et glissez les fichiers d’un panneau à l’autre pour les envoyer ou les télécharger par lots. Ouvrez deux hôtes SSH pour transférer des fichiers entre eux.
- Suivez chaque lot dans la file d’attente en arrière-plan. Vous pouvez suspendre, reprendre ou annuler une tâche, prévisualiser les fichiers et modifier le texte sur place.

### 🖥️ Bureau distant VNC

- Ouvrez un bureau VNC dans une fenêtre dédiée via un tunnel SSH. Ajustez le zoom, passez en plein écran et copiez du texte dans les deux sens.
- Depuis cette fenêtre, ouvrez un terminal SSH ou transférez des fichiers par SFTP. Les transferts déjà lancés continuent après sa fermeture.

## Télécharger et installer

Les liens vers les paquets 2.2.0 seront actifs dès la publication. Pour installer la version actuellement disponible, consultez la page [Dernière version publique](https://github.com/KrisLee1/OriaSSH/releases/latest).

| Plateforme | Paquet v2.2.0 | Installation |
| --- | --- | --- |
| macOS | [Apple Silicon](https://github.com/KrisLee1/OriaSSH/releases/download/v2.2.0/OriaSSH_2.2.0_aarch64.dmg) · [Intel](https://github.com/KrisLee1/OriaSSH/releases/download/v2.2.0/OriaSSH_2.2.0_x64.dmg) | Ouvrez l’image disque et glissez OriaSSH dans Applications. |
| Windows | [x64](https://github.com/KrisLee1/OriaSSH/releases/download/v2.2.0/OriaSSH_2.2.0_x64-setup.exe) · [ARM64](https://github.com/KrisLee1/OriaSSH/releases/download/v2.2.0/OriaSSH_2.2.0_arm64-setup.exe) | Exécutez le programme d’installation et suivez les instructions. |

### Historique des versions

**v2.2.0** Les fiches de service sont gérées par hôte. Vous pouvez définir un mode d’approbation par défaut commun pour un agent. La CLI peut démarrer une redirection sur l’interface de bouclage et ouvrir un service enregistré en une seule demande.

[Notes de version (chinois)](../releases/v2.2.0.md) · [Toutes les versions](https://github.com/KrisLee1/OriaSSH/releases)

## Prise en main

Dans cet exemple, un service web est déjà en cours d’exécution sur le port 3000 du serveur SSH.

1. Ouvrez OriaSSH et choisissez **Ajouter un hôte**. Sélectionnez un hôte détecté dans la configuration SSH ou saisissez ses informations manuellement. La détection lit uniquement la configuration ; elle ne se connecte pas automatiquement.
2. Cliquez sur **+** sur la fiche de l’hôte et ajoutez un service HTTP sur le port `3000`. Reliez la fiche du service à l’ordinateur local en faisant glisser le pointeur pour créer une redirection locale (L). Modifiez-la via le badge L de la fiche. Utilisez `127.0.0.1:3000` comme cible et `127.0.0.1:13000` comme adresse d’écoute locale fixe.
3. Enregistrez et démarrez la redirection. Vérifiez l’empreinte du serveur et authentifiez-vous lorsque l’application vous le demande. Dès que la règle indique **En écoute**, ouvrez `http://127.0.0.1:13000` dans votre navigateur local.

La prochaine fois, démarrez la règle enregistrée. Si la page ne s’ouvre pas, vérifiez que le service distant fonctionne sur le port cible. [guide de dépannage (chinois)](../USAGE.md#查看状态与排查问题)

### Choisir un mode de redirection

| Mode | Cas d’utilisation | Accès au service |
| --- | --- | --- |
| **L · Redirection locale** | Accéder depuis cet ordinateur à une application web, une base de données ou un service VNC du serveur | Se connecter à un port d’écoute local qui mène au service distant via SSH |
| **R · Redirection distante** | Permettre à un serveur d’accéder à un service de développement exécuté sur cet ordinateur | Se connecter à un port d’écoute sur le serveur qui mène au service local via SSH |
| **D · Redirection dynamique** | Atteindre plusieurs adresses internes via un hôte SSH | Ouvrir un navigateur proxy distinct depuis le menu, ou configurer un autre client pour SOCKS5 local |

Vous disposez déjà d’un fichier OriaSSH ? Importez-le depuis **Paramètres → Fichiers de configuration**, vérifiez son contenu et complétez votre authentification avant de démarrer. Les modèles de service importés nécessitent une vérification et une activation explicites. Voir [utiliser une configuration existante (chinois)](../USAGE.md#使用现成配置).

## Captures d’écran

Ces captures en mode clair et sombre proviennent de la démo interactive du site OriaSSH et utilisent des données d’exemple.

| <picture><source media="(prefers-color-scheme: dark)" srcset="../assets/screenshots/connection-map-dark.png"><img src="../assets/screenshots/connection-map-light.png" alt="Carte des connexions"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="../assets/screenshots/terminal-dark.png"><img src="../assets/screenshots/terminal-light.png" alt="Terminal en volets"></picture> |
| :---: | :---: |
| <picture><source media="(prefers-color-scheme: dark)" srcset="../assets/screenshots/files-dark.png"><img src="../assets/screenshots/files-light.png" alt="File de transfert de fichiers"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="../assets/screenshots/vnc-dark.png"><img src="../assets/screenshots/vnc-light.png" alt="Bureau distant VNC"></picture> |

## Documentation et assistance

[Guide utilisateur complet (chinois simplifié)](../USAGE.md) · [guide de dépannage (chinois)](../USAGE.md#查看状态与排查问题) · [guide de développement (chinois simplifié)](../DEVELOPMENT.md) · [GitHub Issues](https://github.com/KrisLee1/OriaSSH/issues)

## Licence

Copyright (C) 2026 KrisLee.

OriaSSH est distribué sous la **GNU General Public License, version 3 uniquement (GPL-3.0-only)**. Le texte intégral figure dans [LICENSE](../../LICENSE).

Ce logiciel est fourni sans aucune garantie, conformément à la licence. Le code, les dépendances et les ressources de tiers conservent leurs licences et mentions respectives. Les textes de licences tiers inclus sont disponibles dans [docs/licenses](../licenses).
