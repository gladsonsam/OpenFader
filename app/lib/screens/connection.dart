// The connections in Settings: scan, probe, connect, and disconnect desks.
// Screens stay constructor-injected so Area A can implement the store.
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/mixer_type.dart';
import '../mixer/components/bar_status.dart' show BarProgressLine;
import '../ui/console.dart';
import 'connection_box.dart';

export '../core/mixer_type.dart';

String _open(String sentence) => sentence.endsWith('.')
    ? sentence.substring(0, sentence.length - 1)
    : sentence;

/// What to say where no mixer was found, without the last full stop.
(String, String) noMixers(ConnectionStore store) {
  if (store.scanning) return ('Searching', 'For mixers on this network');
  if (store.searchRefused) {
    return ('Searching is not allowed yet', 'Tap Discover, then choose Allow');
  }
  if (store.discoveryPermissionHint != null) {
    return ('Searching is not allowed', 'Allow it in the app settings');
  }
  if (!store.probing && store.connectError == null) {
    if (store.scanError case final error? when error.isNotEmpty) {
      final end = error.indexOf('. ');
      return end < 0
          ? (_open(error), 'Tap Discover to try again')
          : (error.substring(0, end), _open(error.substring(end + 2)));
    }
  }
  if (store.lastScan == 'never') {
    return ('Not searched yet', 'Join the Wi-Fi of the mixer, then search');
  }
  return (
    'No mixer found',
    // The system does not tell the app that this was refused.
    !kIsWeb && defaultTargetPlatform == TargetPlatform.iOS
        ? 'Turn it on, and allow Local Network in Settings'
        : 'Turn it on, and join the same Wi-Fi',
  );
}

class ConnDevice {
  final String id;
  final String name;
  final String sub; // model, ip, fw
  final String model;
  final String state;
  final bool connected;
  final MixerType mixerType;
  final bool opensBrowser;

  const ConnDevice({
    required this.id,
    required this.name,
    required this.sub,
    this.model = '',
    this.state = '',
    this.connected = false,
    this.mixerType = MixerType.automatic,
    this.opensBrowser = false,
  });
}

// Implemented by the shell over the live engine.
abstract class ConnectionStore extends ChangeNotifier {
  /// The mixer in use, or what is being done to reach one.
  String get title;

  /// Its state, model and address. Empty without a mixer.
  String get sub;
  bool get isConnected;
  bool get isOffline;

  /// A model is open to make a show for it, without a mixer.
  bool get showOpen;
  bool get scanning;
  String get lastScan;
  String? get scanError;

  String? get lastProbe;

  bool get probing;
  List<ConnDevice> get devices;

  // Lets the start screen probe a row directly instead of parsing the display string.
  String hostOf(String id);
  String canonicalHost(String host);

  String get connectedHost;
  String get linkInfo;
  String get deskInfo;
  int get clientCount;
  List<String> get writers;

  void scan();

  String? checkStatusOf(String host);
  MixerType get lastMixerType;
  void probe(
    String addr, {
    MixerType mixerType = MixerType.automatic,
    String name = '',
  });

  /// Stops the connection being made. The saved mixer is kept.
  void cancelProbe();

  /// The name of the mixer being connected, or its address.
  String get targetName;

  /// Why the current step takes long and what to do, or empty.
  String get progressHint;

  /// What is being done to reach the mixer, or empty.
  String get progressStep;

  /// How far the mixer is that was asked for, from 0 to 1.
  ValueListenable<double> get opening;

  /// Why the last connection was not made.
  String? get connectError;
  void dismissConnectError();
  Future<void> retryProbe();
  void connectDevice(String id);
  void connectSim();
  void disconnect();
  void requestInfo();
  Future<void> scanIfAllowed();
  String? get discoveryPermissionHint;

  /// The settings of the system can be why nothing is found.
  bool get networkSettingsHelp;

  /// The system asked, and the answer was no. It may ask again.
  bool get searchRefused;
  Future<void> openDiscoverySettings();
}

/// The mixer in use, and the ways to another one. A page of Settings.
class ConnectionsDetail extends StatelessWidget {
  final ConnectionStore store;
  final VoidCallback? onOpenDebug;
  final ValueChanged<String>? onConnectServer;
  final ValueChanged<String>? onOpenBrowser;

  /// Shows a code for another device. Null where this one is no host.
  final VoidCallback? onAddDevice;

  /// Above the rest.
  final Widget? notice;

  /// Puts the lines on a page, with what is rarely needed in its menu.
  final Widget Function(List<ConsoleMoreAction> more, List<Widget> children)
  page;

  const ConnectionsDetail({
    super.key,
    required this.store,
    this.onOpenDebug,
    this.onConnectServer,
    this.onOpenBrowser,
    this.onAddDevice,
    this.notice,
    required this.page,
  });

  void _add(BuildContext context) => showConsoleDialog<void>(
    context,
    builder: (_) => AddMixerDialog(
      named: false,
      onSubmit: (addr, _, mixerType) => store.probe(addr, mixerType: mixerType),
    ),
  );

  /// For who looks into a problem.
  void _showDetails(BuildContext context) => showConsoleDialog<void>(
    context,
    builder: (panel) => ListenableBuilder(
      listenable: store,
      builder: (context, _) => ConsoleToolPanel(
        title: 'Technical details',
        keys: [
          ConsoleKey(
            label: 'Refresh',
            icon: Icons.refresh,
            expand: true,
            onPressed: store.requestInfo,
          ),
          if (onOpenDebug case final open?)
            ConsoleKey(
              label: 'Open log',
              icon: Icons.article_outlined,
              expand: true,
              onPressed: () {
                Navigator.pop(panel);
                open();
              },
            ),
        ],
        children: [
          Flexible(child: SingleChildScrollView(child: _facts(context))),
        ],
      ),
    ),
  );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) => Stack(
      children: [
        page(
          [
            if (onAddDevice case final add?)
              ConsoleMoreAction('Add device', Icons.qr_code_2, (_) => add()),
            ConsoleMoreAction(
              'Technical details',
              Icons.info_outline,
              (_) => _showDetails(context),
            ),
          ],
          [
            ?notice,
            ConsoleForm(
              sections: [
                ConsoleFormSection('Mixer', [_current()]),
                ConsoleFormSection('Find a mixer', [
                  _discover(),
                  if (store.networkSettingsHelp)
                    ConsoleFormLine(
                      'Allow network access',
                      icon: Icons.settings_outlined,
                      onPressed: (_) => store.openDiscoverySettings(),
                    ),
                  ConsoleFormLine(
                    'Add manually',
                    icon: Icons.add,
                    unavailableReason: store.probing ? 'Connecting…' : null,
                    onPressed: (_) => _add(context),
                  ),
                ]),
                // Last, so that no other line moves when one is found.
                ConsoleFormSection('On this network', [
                  for (final device in store.devices)
                    if (!device.connected) _deviceLine(device),
                ]),
              ],
            ),
          ],
        ),
        ConsoleFeedback(message: store.scanError, problem: true),
      ],
    ),
  );

  Widget _current() {
    final (action, onAction) = store.probing
        ? ('Cancel', store.cancelProbe)
        : store.isOffline
        ? (null, null)
        : store.isConnected
        ? ('Disconnect', store.disconnect)
        : ('Work offline', store.connectSim);
    return Semantics(
      container: true,
      selected: store.isConnected,
      liveRegion: store.probing,
      child: _MixerLine(
        name: store.title,
        detail: store.sub,
        action: action,
        onAction: onAction,
        progress: store.probing ? store.opening : null,
      ),
    );
  }

  /// It keeps its height, whatever the search says.
  Widget _discover() {
    final (none, hint) = noMixers(store);
    final found = store.devices.any((device) => !device.connected);
    final waits = store.lastScan == 'never' && store.isConnected;
    final busy = store.probing || store.scanning;
    return _MixerLine(
      name: 'Discover',
      detail: store.scanning
          ? 'Searching…'
          : found || waits && !store.searchRefused
          ? 'Look on this network'
          : '$none. $hint',
      icon: Icons.refresh,
      onTap: busy ? null : store.scan,
    );
  }

  Widget _deviceLine(ConnDevice device) {
    final host = store.hostOf(device.id);
    final server = device.mixerType == MixerType.server;
    final onServer = onConnectServer, onBrowser = onOpenBrowser;
    return _MixerLine(
      key: ValueKey(device.id),
      name: device.name,
      detail: device.sub,
      // With a mixer in use the others wait.
      primary:
          !store.isConnected && !store.probing && !device.opensBrowser,
      action: device.opensBrowser ? 'Browser' : 'Connect',
      onAction: store.probing
          ? null
          : device.opensBrowser
          ? onBrowser == null
                ? null
                : () => onBrowser(host)
          : server
          ? onServer == null
                ? null
                : () => onServer(host)
          : () => store.connectDevice(device.id),
      unavailableReason: store.probing
          ? 'Connecting…'
          : device.opensBrowser
          ? 'No browser is available.'
          : 'Disconnect the computer in Settings first.',
    );
  }

  Widget _facts(BuildContext context) => Column(
    spacing: AppDesign.spaceXs,
    children: [
      for (final (name, value) in [
        ('Link', store.linkInfo),
        ('Mixer', store.deskInfo),
        ('Devices', ['${store.clientCount}', ...store.writers].join(', ')),
      ])
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(
              width: MediaQuery.textScalerOf(context)
                  .scale(AppDesign.touchTarget * 2 - AppDesign.spaceMd),
              child: ConsoleText(name, tone: ConsoleTextTone.muted),
            ),
            Expanded(child: ConsoleText(value.isEmpty ? '-' : value)),
          ],
        ),
    ],
  );
}

/// A name with a smaller line under it, and what can be done at the right end.
class _MixerLine extends StatelessWidget {
  final String name, detail;

  /// On a key. Null where there is none.
  final String? action;
  final bool primary;
  final VoidCallback? onAction;
  final String? unavailableReason;

  /// For a line that is a key as a whole.
  final IconData? icon;
  final VoidCallback? onTap;

  /// How far it is while it is being connected.
  final ValueListenable<double>? progress;
  const _MixerLine({
    super.key,
    required this.name,
    required this.detail,
    this.action,
    this.primary = false,
    this.onAction,
    this.unavailableReason,
    this.icon,
    this.onTap,
    this.progress,
  });

  @override
  Widget build(BuildContext context) {
    final body = Padding(
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
      child: Row(
        spacing: AppDesign.spaceMd,
        children: [
          Expanded(
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                ConsoleText(name, maxLines: 1, overflow: TextOverflow.ellipsis),
                if (detail.isNotEmpty)
                  ConsoleText(
                    detail,
                    role: ConsoleTextRole.smallLabel,
                    tone: ConsoleTextTone.muted,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
              ],
            ),
          ),
          if (icon case final icon?)
            Icon(
              icon,
              size: AppDesign.removeIconSize,
              color: ConsolePalette.of(context).mutedText,
            ),
          if (action case final action?)
            Semantics(
              hint: name,
              child: ConsoleReasonTap(
                reason: onAction == null ? unavailableReason : null,
                child: ConsoleButton(
                  label: action,
                  variant: primary
                      ? ConsoleButtonVariant.primary
                      : ConsoleButtonVariant.secondary,
                  onPressed: onAction,
                ),
              ),
            ),
        ],
      ),
    );
    return SizedBox(
      height: ConsoleSectionRow.twoLinesOf(context),
      child: Stack(
        fit: StackFit.expand,
        children: [
          if (icon == null)
            body
          else
            Semantics(
              button: true,
              enabled: onTap != null,
              label: name,
              value: detail,
              onTap: onTap,
              excludeSemantics: true,
              child: Material(
                type: MaterialType.transparency,
                child: InkWell(onTap: onTap, child: body),
              ),
            ),
          if (progress case final progress?)
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: BarProgressLine(progress),
            ),
        ],
      ),
    );
  }
}
