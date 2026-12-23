// Connection screen: scan, probe, connect, and disconnect desks.
// Screens stay constructor-injected so Area A can implement the store.
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../core/join_link.dart';
import '../mixer/components/bar_status.dart' show BarProgressLine;
import '../ui/console.dart';

// Automatic asks every registered hardware driver to identify the host.
enum MixerType {
  automatic('Automatic', 'auto'),
  xair('Behringer X-Air', 'xair'),
  x32('Behringer X32', 'x32'),
  dl32s('Mackie DL32S', 'dl32s'),
  wing('Behringer WING', 'wing'),
  server('OpenFader computer', 'openfader-server');

  const MixerType(this.label, this.driver);
  final String label;
  final String driver;

  static MixerType fromDriver(String driver) => values.firstWhere(
    (type) => type.driver == driver,
    orElse: () => automatic,
  );
}

/// Mixers in a list on a surface of its own, under its name.
class MixerList extends StatelessWidget {
  final String title;

  /// In the place of the first mixer while there is none: what is going on,
  /// and what to do.
  final (String, String) empty;

  /// At the right of the name.
  final Widget? end;
  final List<Widget> rows;

  /// About one of the rows: what is being done, why it takes long, or why it
  /// failed. All have the same room, so nothing moves from one to the next.
  final String message;
  const MixerList({
    super.key,
    required this.title,
    this.empty = ('', ''),
    this.end,
    required this.rows,
    this.message = '',
  });

  @override
  Widget build(BuildContext context) => ConsoleSections(
    children: [
      Padding(
        // The key at the right brings room of its own.
        padding: end == null
            ? AppDesign.panelPadding
            : AppDesign.panelPadding.copyWith(
                top: AppDesign.spaceXs,
                bottom: AppDesign.spaceXs,
              ),
        child: ConsoleGroupTitle(title, end: end),
      ),
      if (rows.isEmpty)
        Semantics(
          liveRegion: true,
          child: ConstrainedBox(
            constraints: BoxConstraints(
              minHeight: ConsoleSectionRow.twoLinesOf(context),
            ),
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppDesign.spaceMd,
                vertical: AppDesign.spaceXs,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                mainAxisAlignment: MainAxisAlignment.center,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  ConsoleText(empty.$1, role: ConsoleTextRole.controlLabel),
                  if (empty.$2.isNotEmpty)
                    ConsoleText(
                      empty.$2,
                      role: ConsoleTextRole.caption,
                      tone: ConsoleTextTone.muted,
                    ),
                ],
              ),
            ),
          ),
        ),
      ...rows,
      if (message.isNotEmpty)
        Padding(
          padding: AppDesign.panelPadding,
          child: ConstrainedBox(
            constraints: BoxConstraints(
              minHeight:
                  ConsoleStatusLine.heightOf(context, ConsoleTextRole.body) * 3,
            ),
            child: Semantics(liveRegion: true, child: ConsoleText(message)),
          ),
        ),
    ],
  );
}

/// What to say where no mixer was found. [others] is for a list beside the
/// mixers that are known already.
(String, String) noMixers(ConnectionStore store, {bool others = false}) {
  if (store.scanning) return ('Searching', 'For mixers on this network');
  if (store.searchRefused) {
    return ('Searching is not allowed yet', 'Tap Search, then choose Allow');
  }
  if (store.discoveryPermissionHint != null) {
    return ('Searching is not allowed', 'Allow it in the app settings');
  }
  if (!store.probing && store.connectError == null) {
    if (store.scanError case final error? when error.isNotEmpty) {
      final end = error.indexOf('. ');
      return end < 0
          ? (error, 'Tap Search to try again')
          : (error.substring(0, end), error.substring(end + 2));
    }
  }
  if (store.lastScan == 'never') {
    return ('Not searched yet', 'Join the Wi-Fi of the mixer, then search');
  }
  if (others) return ('No others found', '');
  return (
    'No mixer found',
    // The system does not tell the app that this was refused.
    defaultTargetPlatform == TargetPlatform.iOS
        ? 'Turn it on, and allow Local Network in Settings'
        : 'Turn it on, and join the same Wi-Fi',
  );
}

/// Looks for mixers on the network, and says so while it does.
class MixerSearchKey extends StatelessWidget {
  final bool searching;
  final VoidCallback onSearch;

  /// The one thing to do on the page.
  final bool primary;
  const MixerSearchKey({
    super.key,
    required this.searching,
    required this.onSearch,
    this.primary = false,
  });

  @override
  Widget build(BuildContext context) => ConsoleKey(
    label: searching ? 'Searching' : 'Search',
    semanticLabel: searching ? 'Searching for mixers' : 'Search for mixers',
    icon: Icons.search,
    on: primary && !searching,
    tone: ConsoleKeyTone.accent,
    // The same for both words, and as wide as the keys of the rows.
    width: MixerRow.actionWidth,
    horizontalPadding: AppDesign.spaceSm,
    onPressed: searching ? null : onSearch,
  );
}

/// One mixer in a list: whether it is there, its name, where it is, and what
/// can be done with it.
class MixerRow extends StatelessWidget {
  final String name;
  final String detail;

  /// The mixer in use. A line around the row shows it.
  final bool current;

  /// It answered. A ring without a fill stands for one that did not yet.
  final bool reachable;

  /// Null where there is nothing to do.
  final String? action;
  final VoidCallback? onAction;
  final String? unavailableReason;

  /// [action] is the one thing to do on the page.
  final bool primary;

  /// How far it is while it is being connected. A line along the lower edge
  /// shows it.
  final ValueListenable<double>? progress;
  const MixerRow({
    super.key,
    this.progress,
    required this.name,
    this.detail = '',
    this.current = false,
    this.reachable = false,
    this.action,
    this.onAction,
    this.unavailableReason,
    this.primary = false,
  });

  /// One for all rows, so the keys stand under each other.
  static const actionWidth = AppDesign.touchTarget * 2 + AppDesign.spaceXl;

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final row = SizedBox(
      height: ConsoleSectionRow.twoLinesOf(context),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
        child: Row(
          spacing: AppDesign.spaceMd,
          children: [
            Container(
              width: AppDesign.spaceSm,
              height: AppDesign.spaceSm,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: reachable ? p.success : null,
                border: reachable ? null : Border.all(color: p.mutedText),
              ),
            ),
            Expanded(
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  ConsoleShrink(
                    child: ConsoleText(
                      name,
                      role: ConsoleTextRole.controlLabel,
                      weight: FontWeight.w600,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  if (detail.isNotEmpty)
                    ConsoleShrink(
                      child: ConsoleText(
                        detail,
                        role: ConsoleTextRole.caption,
                        tone: ConsoleTextTone.muted,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                ],
              ),
            ),
            if (action case final label?)
              ConsoleKey(
                label: label,
                semanticLabel: '$label, $name',
                on: primary && onAction != null,
                tone: ConsoleKeyTone.accent,
                width: actionWidth,
                horizontalPadding: AppDesign.spaceSm,
                onPressed: onAction,
                unavailableReason: unavailableReason,
              ),
          ],
        ),
      ),
    );
    return Semantics(
      container: true,
      selected: current,
      liveRegion: progress != null,
      child: Stack(
        children: [
          row,
          if (current)
            Positioned.fill(
              child: IgnorePointer(
                child: Container(
                  margin: const EdgeInsets.all(AppDesign.spaceXs / 2),
                  decoration: BoxDecoration(
                    borderRadius: AppDesign.radius,
                    border: Border.all(
                      color: p.selectedLine,
                      width: p.selectedWidth,
                    ),
                  ),
                ),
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

/// Why no mixer can be found, and the way to change that. Only where
/// [ConnectionStore.discoveryPermissionHint] says so.
class DiscoveryPermission extends StatelessWidget {
  final String hint;
  final VoidCallback onOpen;
  const DiscoveryPermission({
    super.key,
    required this.hint,
    required this.onOpen,
  });

  @override
  Widget build(BuildContext context) => ConsoleGroup(
    title: 'Network access',
    children: [
      ConsoleText(hint, tone: ConsoleTextTone.muted),
      ConsoleKey(
        label: 'Open app settings',
        icon: Icons.settings_outlined,
        expand: true,
        onPressed: onOpen,
      ),
    ],
  );
}

/// The way to use the mixer from another device too.
class OtherDevices extends StatelessWidget {
  final VoidCallback onAdd;
  const OtherDevices({super.key, required this.onAdd});

  @override
  Widget build(BuildContext context) => ConsoleGroup(
    title: 'Other devices',
    note: 'Phones, tablets and browsers can join',
    end: ConsoleKey(
      label: 'Add device',
      icon: Icons.qr_code_2,
      horizontalPadding: AppDesign.spaceSm,
      onPressed: onAdd,
    ),
  );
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

            // The mixer in use has a surface to itself.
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
            final mixers = [
              MixerList(
                title: 'Current mixer',
                rows: [
                  MixerRow(
                    name: store.title,
                    detail: store.sub,
                    reachable: store.isConnected && !store.isOffline,
                    action: action,
                    onAction: onAction,
                    progress: store.probing ? store.opening : null,
                  ),
                ],
              ),
              MixerList(
                title: 'Mixers found',
                empty: noMixers(store),
                end: MixerSearchKey(
                  searching: store.scanning,
                  onSearch: store.scan,
                ),
                rows: [for (final device in found) _deviceRow(device)],
              ),
              if (store.discoveryPermissionHint case final hint?)
                DiscoveryPermission(
                  hint: hint,
                  onOpen: store.openDiscoverySettings,
                ),
            ];
            final others = [
              ConsoleGroup(
                title: 'Connect by address',
                children: [
                  _named(
                    'Type',
                    ConsoleSelect<MixerType>(
                      label: 'Type',
                      expand: true,
                      maxWidth: double.infinity,
                      value: _mixerType,
                      options: [
                        for (final type in MixerType.values)
                          if (type != MixerType.server) (type, type.label),
                      ],
                      onChanged: store.probing
                          ? null
                          : (type) => setState(() => _mixerType = type),
                    ),
                  ),
                  _named(
                    'Address',
                    Semantics(
                      label: 'Address',
                      child: TextField(
                        controller: _ipCtl,
                        keyboardType: TextInputType.url,
                        autocorrect: false,
                        style: consoleTextStyle(
                          context,
                          ConsoleTextRole.controlLabel,
                        ),
                        decoration: const InputDecoration(
                          hintText: '192.168.1.20 or a join link',
                          isDense: true,
                        ),
                        onSubmitted: probe,
                      ),
                    ),
                  ),
                  ConsoleKey(
                    label: 'Connect',
                    expand: true,
                    onPressed: store.probing ? null : () => probe(_ipCtl.text),
                    unavailableReason: 'Connecting…',
                  ),
                ],
              ),
              if (widget.onAddDevice case final add?) OtherDevices(onAdd: add),
              ConsoleGroup(
                title: 'Technical details',
                end: ConsoleKey(
                  label: _details ? 'Hide' : 'Show',
                  semanticLabel: _details
                      ? 'Hide technical details'
                      : 'Show technical details',
                  width: AppDesign.inlineLabelWidth,
                  onPressed: () => setState(() => _details = !_details),
                ),
                children: [
                  if (_details) ...[
                    _facts(store),
                    ConsoleKeys(
                      fill: true,
                      children: [
                        ConsoleKey(
                          label: 'Refresh',
                          icon: Icons.refresh,
                          expand: true,
                          onPressed: store.requestInfo,
                        ),
                        if (widget.onOpenDebug case final open?)
                          ConsoleKey(
                            label: 'Open log',
                            icon: Icons.article_outlined,
                            expand: true,
                            onPressed: open,
                          ),
                      ],
                    ),
                  ],
                ],
              ),
            ];
            Widget column(List<Widget> children) => Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: AppDesign.spaceMd,
              children: children,
            );
            final size = MediaQuery.sizeOf(context);
            final beside =
                size.width >= AppDesign.twoColumnBreakpoint ||
                AppDesign.landscapePhone(size);
            return Stack(
              children: [
                SingleChildScrollView(
                  padding: const EdgeInsets.all(AppDesign.spaceMd),
                  child: Center(
                    child: ConstrainedBox(
                      constraints: BoxConstraints(
                        maxWidth:
                            AppDesign.dialogMaxWidth * (beside ? 2 : 1) +
                            (beside ? AppDesign.spaceMd : 0),
                      ),
                      child: beside
                          ? Row(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              spacing: AppDesign.spaceMd,
                              children: [
                                Expanded(child: column(mixers)),
                                Expanded(child: column(others)),
                              ],
                            )
                          : column([...mixers, ...others]),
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

  Widget _named(String name, Widget child) => Row(
    spacing: AppDesign.spaceSm,
    children: [
      SizedBox(
        width: AppDesign.inlineLabelWidth,
        child: ExcludeSemantics(
          child: ConsoleText(name, tone: ConsoleTextTone.muted),
        ),
      ),
      Expanded(child: child),
    ],
  );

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
