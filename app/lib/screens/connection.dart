// Connection screen: scan, probe, connect, and disconnect desks.
// Screens stay constructor-injected so Area A can implement the store.
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/mixer_type.dart';
import '../ui/console.dart';
import 'connection_box.dart';

export '../core/mixer_type.dart';

/// What to say where no mixer was found.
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
          ? (error, 'Tap Discover to try again')
          : (error.substring(0, end), error.substring(end + 2));
    }
  }
  if (store.lastScan == 'never') {
    return ('Not searched yet', 'Join the Wi-Fi of the mixer, then search');
  }
  return (
    'No mixer found',
    // The system does not tell the app that this was refused.
    defaultTargetPlatform == TargetPlatform.iOS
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

  /// The system asked, and the answer was no. It may ask again.
  bool get searchRefused;
  Future<void> openDiscoverySettings();
}

class U4ConnectionPage extends StatefulWidget {
  final ConnectionStore store;
  final VoidCallback? onOpenDebug;
  final ValueChanged<String>? onConnectServer;
  final ValueChanged<String>? onOpenBrowser;

  /// Shows a code for another device. Null where this one is no host.
  final VoidCallback? onAddDevice;

  const U4ConnectionPage({
    super.key,
    required this.store,
    this.onOpenDebug,
    this.onConnectServer,
    this.onOpenBrowser,
    this.onAddDevice,
  });

  @override
  State<U4ConnectionPage> createState() => _U4ConnectionPageState();
}

class _U4ConnectionPageState extends State<U4ConnectionPage> {
  void _add() => showConsoleDialog<void>(
    context,
    builder: (_) => AddMixerDialog(
      named: false,
      onSubmit: (addr, _, mixerType) =>
          widget.store.probe(addr, mixerType: mixerType),
    ),
  );

  /// For who looks into a problem.
  void _showDetails() => showConsoleDialog<void>(
    context,
    builder: (panel) => ListenableBuilder(
      listenable: widget.store,
      builder: (context, _) => ConsoleToolPanel(
        title: 'Technical details',
        keys: [
          ConsoleKey(
            label: 'Refresh',
            icon: Icons.refresh,
            expand: true,
            onPressed: widget.store.requestInfo,
          ),
          if (widget.onOpenDebug case final open?)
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
          Flexible(child: SingleChildScrollView(child: _facts(widget.store))),
        ],
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final sizes = ConnectionSizes.of(context);
    return Scaffold(
      backgroundColor: ConsolePalette.of(context).page,
      body: SafeArea(
        child: ListenableBuilder(
          listenable: widget.store,
          builder: (context, _) {
            final store = widget.store;
            // The mixer in use has the first row.
            final others = [
              for (final device in store.devices)
                if (!device.connected) device,
            ];
            final (action, onAction) = store.probing
                ? ('Cancel', store.cancelProbe)
                : store.isOffline
                ? (null, null)
                : store.isConnected
                ? ('Disconnect', store.disconnect)
                : ('Work offline', store.connectSim);
            final (none, hint) = noMixers(store);
            final scan = store.probing || store.scanning ? null : store.scan;
            return Stack(
              children: [
                SizedBox.expand(
                  child: SingleChildScrollView(
                    padding: const EdgeInsets.all(AppDesign.spaceMd),
                    child: Center(
                      heightFactor: 1,
                      child: ConstrainedBox(
                        constraints: BoxConstraints(maxWidth: sizes.width),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          spacing: AppDesign.spaceLg,
                          children: [
                            ConnectionBox(
                              title: 'Connections',
                              empty: others.isEmpty ? '$none\n$hint' : '',
                              rows: [
                                Semantics(
                                  container: true,
                                  selected: store.isConnected,
                                  liveRegion: store.probing,
                                  child: ConnectionRow(
                                    name: store.title,
                                    detail: store.sub,
                                    action: action,
                                    onAction: onAction,
                                    progress: store.probing
                                        ? store.opening
                                        : null,
                                  ),
                                ),
                                for (final device in others) _deviceRow(device),
                              ],
                              onRefresh: scan,
                              onDiscover: scan,
                              onAdd: store.probing ? null : _add,
                              more: [
                                if (widget.onAddDevice case final add?)
                                  ConsoleMoreAction(
                                    'Add device',
                                    Icons.qr_code_2,
                                    (_) => add(),
                                  ),
                                ConsoleMoreAction(
                                  'Technical details',
                                  Icons.info_outline,
                                  (_) => _showDetails(),
                                ),
                              ],
                            ),
                            if (store.discoveryPermissionHint != null)
                              ConsoleButton(
                                label: 'Allow network access',
                                size: sizes.button,
                                icon: Icons.settings_outlined,
                                onPressed: store.openDiscoverySettings,
                              ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                ConsoleFeedback(message: store.scanError, problem: true),
              ],
            );
          },
        ),
      ),
    );
  }

  Widget _deviceRow(ConnDevice device) {
    final host = widget.store.hostOf(device.id);
    final server = device.mixerType == MixerType.server;
    final onServer = widget.onConnectServer, onBrowser = widget.onOpenBrowser;
    return ConnectionRow(
      key: ValueKey(device.id),
      name: device.name,
      detail: device.sub,
      // With a mixer in use the others wait.
      primary: !widget.store.isConnected && !widget.store.probing,
      action: device.opensBrowser ? 'Browser' : 'Connect',
      onAction: widget.store.probing
          ? null
          : device.opensBrowser
          ? onBrowser == null
                ? null
                : () => onBrowser(host)
          : server
          ? onServer == null
                ? null
                : () => onServer(host)
          : () => widget.store.connectDevice(device.id),
      unavailableReason: widget.store.probing
          ? 'Connecting…'
          : device.opensBrowser
          ? 'No browser is available.'
          : 'Disconnect the computer in Settings first.',
    );
  }

  Widget _facts(ConnectionStore store) => Column(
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
