// Connection screen: scan, probe, connect, and disconnect desks.
// Screens stay constructor-injected so Area A can implement the store.
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/join_link.dart';
import '../engine.dart' show LoadProgress;
import '../ui/console.dart';

// Automatic asks every registered hardware driver to identify the host.
enum MixerType {
  automatic('Automatic', 'auto'),
  xair('Behringer X-Air', 'xair'),
  x32('Behringer X32', 'x32'),
  dl32s('Mackie DL32S', 'dl32s'),
  wing('Behringer WING', 'wing'),
  server('OpenFader server', 'openfader-server');

  const MixerType(this.label, this.driver);
  final String label;
  final String driver;

  static MixerType fromDriver(String driver) => values.firstWhere(
    (type) => type.driver == driver,
    orElse: () => automatic,
  );
}

/// The rows of [ConsoleSections] that belong together, such as a list that
/// scrolls inside a panel.
class ConnectionRows extends StatelessWidget {
  final List<Widget> children;
  const ConnectionRows({super.key, required this.children});

  @override
  Widget build(BuildContext context) {
    final line = ConsolePalette.of(context).line;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final (index, child) in children.indexed) ...[
          if (index > 0)
            ColoredBox(color: line, child: const SizedBox(height: 1)),
          child,
        ],
      ],
    );
  }
}

/// Names a list of mixers and holds the key that searches for them. The key
/// shows the search while it runs.
class MixerListTitle extends StatelessWidget {
  final String title;

  /// What a search has brought, at the right.
  final String status;
  final bool searching;
  final VoidCallback onSearch;

  /// A key before the search.
  final Widget? action;
  const MixerListTitle({
    super.key,
    required this.title,
    this.status = '',
    required this.searching,
    required this.onSearch,
    this.action,
  });

  @override
  Widget build(BuildContext context) => ConsoleSectionRow(
    children: [
      Expanded(
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
          child: Row(
            spacing: AppDesign.spaceSm,
            children: [
              Expanded(
                child: ConsoleText(
                  title,
                  role: ConsoleTextRole.sectionTitle,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
              Semantics(
                liveRegion: true,
                child: ConsoleText(
                  status,
                  role: ConsoleTextRole.smallLabel,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                ),
              ),
            ],
          ),
        ),
      ),
      ?action,
      ConsoleKey(
        label: 'Find mixers',
        section: true,
        width: AppDesign.touchTarget + AppDesign.spaceSm,
        onPressed: searching ? null : onSearch,
        unavailableReason: 'Searching…',
        glyph: searching
            ? const SizedBox.square(
                dimension: AppDesign.iconSize,
                child: CircularProgressIndicator(strokeWidth: 2),
              )
            : const Icon(Icons.search, size: AppDesign.iconSize),
      ),
    ],
  );
}

/// One mixer in a list: whether it is there, its name, where it is, and what
/// can be done with it.
class MixerRow extends StatelessWidget {
  final String name;
  final String detail;

  /// The mixer in use.
  final bool current;

  /// It answered. A ring without a fill stands for one that did not yet.
  final bool reachable;

  /// Null where there is nothing to do.
  final String? action;
  final VoidCallback? onAction;
  final String? unavailableReason;
  const MixerRow({
    super.key,
    required this.name,
    this.detail = '',
    this.current = false,
    this.reachable = false,
    this.action,
    this.onAction,
    this.unavailableReason,
  });

  static const height = AppDesign.touchTarget + AppDesign.spaceMd;

  /// One for all rows, so the keys stand under each other.
  static const _actionWidth =
      AppDesign.touchTarget * 2 + AppDesign.spaceXl + AppDesign.spaceSm;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return Semantics(
      container: true,
      selected: current,
      child: ColoredBox(
        color: current ? p.selected : p.rowSurface,
        child: ConsoleSectionRow(
          height: height,
          children: [
            Expanded(
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceMd,
                ),
                child: Row(
                  spacing: AppDesign.spaceMd,
                  children: [
                    Container(
                      width: AppDesign.spaceSm,
                      height: AppDesign.spaceSm,
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: reachable ? p.success : null,
                        border: reachable
                            ? null
                            : Border.all(color: p.mutedText),
                      ),
                    ),
                    Expanded(
                      child: Column(
                        mainAxisAlignment: MainAxisAlignment.center,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          ConsoleText(
                            name,
                            role: ConsoleTextRole.controlLabel,
                            weight: FontWeight.w600,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          if (detail.isNotEmpty)
                            ConsoleText(
                              detail,
                              role: ConsoleTextRole.caption,
                              tone: ConsoleTextTone.muted,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
            if (action case final label?)
              ConsoleKey(
                label: label,
                semanticLabel: '$label, $name',
                section: true,
                width: _actionWidth,
                height: height,
                onPressed: onAction,
                unavailableReason: unavailableReason,
              ),
          ],
        ),
      ),
    );
  }
}

class MixerTypeRow extends StatelessWidget {
  final MixerType value;
  final ValueChanged<MixerType>? onChanged;
  final bool includeServer;
  const MixerTypeRow({
    super.key,
    required this.value,
    this.onChanged,
    this.includeServer = false,
  });

  @override
  Widget build(BuildContext context) => ConsoleSelectRow<MixerType>(
    label: 'Type',
    value: value,
    options: [
      for (final type in MixerType.values.where(
        (type) => includeServer || type != MixerType.server,
      ))
        (type, type.label),
    ],
    onChanged: onChanged,
  );
}

/// A field behind its name, in line with [MixerTypeRow].
class MixerFieldRow extends StatelessWidget {
  final String label;
  final String hint;
  final TextEditingController controller;
  final TextInputType? keyboardType;
  final ValueChanged<String>? onChanged;
  final ValueChanged<String> onSubmitted;

  /// A key behind it.
  final Widget? end;
  const MixerFieldRow({
    super.key,
    required this.label,
    this.hint = '',
    required this.controller,
    this.keyboardType,
    this.onChanged,
    required this.onSubmitted,
    this.end,
  });

  @override
  Widget build(BuildContext context) => ConsoleSectionRow(
    children: [
      Container(
        width: AppDesign.touchTarget * 2,
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        alignment: Alignment.centerLeft,
        child: ExcludeSemantics(
          child: ConsoleText(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ),
      Expanded(
        child: Center(
          child: Semantics(
            label: label,
            child: TextField(
              controller: controller,
              keyboardType: keyboardType,
              autocorrect: false,
              textAlignVertical: TextAlignVertical.center,
              style: consoleTextStyle(context, ConsoleTextRole.controlLabel),
              decoration: InputDecoration(
                hintText: hint,
                isDense: true,
                filled: false,
                border: InputBorder.none,
                enabledBorder: InputBorder.none,
                focusedBorder: InputBorder.none,
              ),
              onChanged: onChanged,
              onSubmitted: onSubmitted,
            ),
          ),
        ),
      ),
      ?end,
    ],
  );
}

class ConnDevice {
  final String id;
  final String name;
  final String sub; // model, ip, fw
  final String state;
  final bool connected;
  final MixerType mixerType;
  final bool opensBrowser;

  const ConnDevice({
    required this.id,
    required this.name,
    required this.sub,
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
  String get connectionProgress;
  void probe(
    String addr, {
    MixerType mixerType = MixerType.automatic,
    String name = '',
  });

  /// Stops the connection being made. The saved mixer is kept.
  void cancelProbe();

  /// The name of the mixer being connected, or its address.
  String get targetName;

  /// Steps and counts from the engine.
  ValueListenable<LoadProgress?> get loadProgress;

  /// Why the current step takes long and what to do, or empty.
  String get progressHint;

  /// The mixer is open and has been reading long enough to say so.
  bool get loadShown;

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
  Future<void> openDiscoverySettings();
}

class DiscoveryPermissionAction extends StatelessWidget {
  const DiscoveryPermissionAction({super.key, required this.store});

  final ConnectionStore store;

  @override
  Widget build(BuildContext context) {
    final hint = store.discoveryPermissionHint;
    if (hint == null) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.only(top: AppDesign.spaceMd),
      child: ConsoleNavigationTile(
        outlined: true,
        label: 'Open app settings',
        detail: hint,
        leading: const Icon(Icons.settings_outlined),
        onTap: store.openDiscoverySettings,
      ),
    );
  }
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
  final _ipCtl = TextEditingController();
  MixerType _mixerType = MixerType.automatic;
  bool _details = false;

  @override
  void dispose() {
    _ipCtl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: ConsolePalette.of(context).page,
      body: SafeArea(
        child: ListenableBuilder(
          listenable: widget.store,
          builder: (context, _) {
            final store = widget.store;
            void probe(String text) {
              final a = text.trim();
              if (JoinLink.matches(a)) {
                _ipCtl.clear();
                openedJoinLink.value = a;
              } else if (a.isNotEmpty) {
                FocusScope.of(context).unfocus();
                store.probe(a, mixerType: _mixerType);
              }
            }

            // The mixer in use has the first row to itself.
            final found = [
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
            return SingleChildScrollView(
              padding: const EdgeInsets.all(AppDesign.spaceMd),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  ConsoleSections(
                    children: [
                      MixerListTitle(
                        title: 'Mixers',
                        status:
                            found.isEmpty &&
                                !store.scanning &&
                                store.lastScan != 'never'
                            ? 'None found'
                            : '',
                        searching: store.scanning,
                        onSearch: store.scan,
                      ),
                      MixerRow(
                        name: store.title,
                        detail: store.sub,
                        current: store.isConnected,
                        reachable: store.isConnected && !store.isOffline,
                        action: action,
                        onAction: onAction,
                      ),
                      for (final device in found) _deviceRow(device),
                    ],
                  ),
                  DiscoveryPermissionAction(store: store),
                  ConsoleFeedback(message: store.scanError, problem: true),
                  const ConsoleSectionTitle('Connect manually'),
                  ConsoleSections(
                    children: [
                      MixerTypeRow(
                        value: _mixerType,
                        onChanged: store.probing
                            ? null
                            : (type) => setState(() => _mixerType = type),
                      ),
                      MixerFieldRow(
                        label: 'Address',
                        hint: '192.168.1.120',
                        controller: _ipCtl,
                        keyboardType: TextInputType.url,
                        onSubmitted: probe,
                        end: ConsoleKey(
                          label: 'Connect',
                          section: true,
                          width: AppDesign.inlineLabelWidth,
                          onPressed: store.probing
                              ? null
                              : () => probe(_ipCtl.text),
                          unavailableReason: 'Connecting…',
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: AppDesign.spaceMd),
                  ConsoleSections(
                    children: [
                      if (widget.onAddDevice case final add?)
                        ConsoleKey(
                          label: 'Add a device',
                          icon: Icons.qr_code_2,
                          section: true,
                          width: double.infinity,
                          trailing: const ConsoleEndIcon(Icons.chevron_right),
                          onPressed: add,
                        ),
                      ConsoleKey(
                        label: 'Technical details',
                        semanticLabel: _details
                            ? 'Hide technical details'
                            : 'Show technical details',
                        icon: Icons.info_outline,
                        section: true,
                        width: double.infinity,
                        trailing: ConsoleEndIcon(
                          _details ? Icons.expand_less : Icons.expand_more,
                        ),
                        onPressed: () => setState(() => _details = !_details),
                      ),
                      if (_details) ...[
                        _facts(store),
                        ConsoleSectionRow(
                          children: [
                            Expanded(
                              child: ConsoleKey(
                                label: 'Refresh',
                                section: true,
                                onPressed: store.requestInfo,
                              ),
                            ),
                            if (widget.onOpenDebug case final open?)
                              Expanded(
                                child: ConsoleKey(
                                  label: 'Open log',
                                  section: true,
                                  onPressed: open,
                                ),
                              ),
                          ],
                        ),
                      ],
                    ],
                  ),
                ],
              ),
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
    return MixerRow(
      name: device.name,
      detail: device.sub,
      reachable: true,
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
          : 'Leave the current server in Settings before connecting to another.',
    );
  }

  Widget _facts(ConnectionStore store) => Padding(
    padding: AppDesign.panelPadding,
    child: Column(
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
                width: AppDesign.touchTarget * 2 - AppDesign.spaceMd,
                child: ConsoleText(name, tone: ConsoleTextTone.muted),
              ),
              Expanded(child: ConsoleText(value.isEmpty ? '-' : value)),
            ],
          ),
      ],
    ),
  );
}
