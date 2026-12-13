// Connection screen: scan, probe, connect, and disconnect desks.
// Screens stay constructor-injected so Area A can implement the store.
import 'package:material_ui/material_ui.dart';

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

class MixerTypeField extends StatelessWidget {
  final MixerType value;
  final ValueChanged<MixerType>? onChanged;
  final bool includeServer;
  const MixerTypeField({
    super.key,
    required this.value,
    this.onChanged,
    this.includeServer = false,
  });

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      const ConsoleText(
        'Mixer type',
        role: ConsoleTextRole.controlLabel,
        tone: ConsoleTextTone.muted,
      ),
      const SizedBox(height: AppDesign.spaceXs),
      ConsoleSelect<MixerType>(
        label: 'Mixer type',
        value: value,
        displayLabel: value.label,
        expand: true,
        maxWidth: double.infinity,
        options: [
          for (final type in MixerType.values.where(
            (type) => includeServer || type != MixerType.server,
          ))
            (type, type.label),
        ],
        onChanged: onChanged,
      ),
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
  String get title;
  String get sub;
  bool get isConnected;
  bool get isOffline;
  bool get scanning;
  String get lastScan;
  String? get scanError;
  String? get errorAt;
  String? get lastProbe;
  int get probeAttempt;
  bool get probing;
  List<ConnDevice> get devices;
  String? get emptyText;

  // Lets the start screen probe a row directly instead of parsing the display string.
  String hostOf(String id);
  String canonicalHost(String host);

  String get connectedHost;
  String get linkInfo;
  String get deskInfo;
  int get clientCount;
  List<String> get writers;

  void scan();
  void refreshKnown(List<String> hosts);
  String? checkStatusOf(String host);
  MixerType get lastMixerType;
  String get connectionProgress;
  void probe(String addr, {MixerType mixerType = MixerType.automatic});
  Future<void> retryProbe();
  void connectDevice(String id);
  void connectSim();
  void disconnect();
  void requestInfo();
  void clearError();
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

  const U4ConnectionPage({
    super.key,
    required this.store,
    this.onOpenDebug,
    this.onConnectServer,
    this.onOpenBrowser,
  });

  @override
  State<U4ConnectionPage> createState() => _U4ConnectionPageState();
}

class _U4ConnectionPageState extends State<U4ConnectionPage> {
  final _ipCtl = TextEditingController();
  MixerType _mixerType = MixerType.automatic;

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
            final palette = ConsolePalette.of(context);
            return SingleChildScrollView(
              padding: AppDesign.pagePadding,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _StatusCard(store: store),
                  const SizedBox(height: AppDesign.spaceLg),
                  Text(
                    'CONNECT A MIXER',
                    style: TextStyle(
                      fontSize: AppDesign.caption,
                      fontWeight: FontWeight.w700,
                      color: palette.textSecondary,
                    ),
                  ),
                  const SizedBox(height: AppDesign.spaceXs),
                  Text(
                    store.isOffline
                        ? 'Find a mixer on this network or connect directly by IP.'
                        : 'Find a mixer on this network, or continue without hardware.',
                    style: TextStyle(
                      fontSize: AppDesign.caption,
                      color: palette.mutedText,
                    ),
                  ),
                  const SizedBox(height: AppDesign.spaceMd),
                  Row(
                    children: [
                      Expanded(
                        child: _Btn(
                          label: store.scanning ? 'Searching…' : 'Find mixers',
                          enabled: !store.scanning,
                          primary: true,
                          onTap: store.scan,
                        ),
                      ),
                      if (!store.isConnected) ...[
                        const SizedBox(width: AppDesign.spaceSm),
                        Expanded(
                          child: _Btn(
                            label: 'Work offline',
                            onTap: store.connectSim,
                          ),
                        ),
                      ],
                      if (store.isConnected && !store.isOffline) ...[
                        const SizedBox(width: AppDesign.spaceSm),
                        Expanded(
                          child: _Btn(
                            label: 'Disconnect',
                            danger: true,
                            onTap: store.disconnect,
                          ),
                        ),
                      ],
                    ],
                  ),
                  DiscoveryPermissionAction(store: store),
                  ConsoleFeedback(message: store.scanError),
                  const SizedBox(height: AppDesign.spaceLg),
                  Text(
                    'AVAILABLE MIXERS',
                    style: TextStyle(
                      fontSize: AppDesign.caption,
                      fontWeight: FontWeight.w700,
                      color: ConsolePalette.of(context).textSecondary,
                    ),
                  ),
                  const SizedBox(height: 6),
                  if (store.devices.isEmpty)
                    Text(
                      store.emptyText ??
                          'Scan this network to find available mixers.',
                      style: TextStyle(
                        fontSize: AppDesign.caption,
                        color: ConsolePalette.of(context).mutedText,
                      ),
                    )
                  else
                    for (final d in store.devices)
                      _DeviceRow(
                        device: d,
                        onConnect: d.opensBrowser
                            ? widget.onOpenBrowser == null
                                  ? null
                                  : () => widget.onOpenBrowser!(
                                      store.hostOf(d.id),
                                    )
                            : d.mixerType == MixerType.server
                            ? widget.onConnectServer == null
                                  ? null
                                  : () => widget.onConnectServer!(
                                      store.hostOf(d.id),
                                    )
                            : () => store.connectDevice(d.id),
                        unavailableReason:
                            !d.opensBrowser &&
                                d.mixerType == MixerType.server &&
                                widget.onConnectServer == null
                            ? 'Leave the current server in Settings before connecting to another.'
                            : null,
                      ),
                  const SizedBox(height: AppDesign.spaceLg),
                  Text(
                    'CONNECT MANUALLY',
                    style: TextStyle(
                      fontSize: AppDesign.caption,
                      fontWeight: FontWeight.w700,
                      color: ConsolePalette.of(context).textSecondary,
                    ),
                  ),
                  const SizedBox(height: 6),
                  MixerTypeField(
                    value: _mixerType,
                    onChanged: store.probing
                        ? null
                        : (type) => setState(() => _mixerType = type),
                  ),
                  const SizedBox(height: AppDesign.spaceSm),
                  Row(
                    children: [
                      Expanded(
                        child: Container(
                          padding: const EdgeInsets.symmetric(horizontal: 10),
                          decoration: BoxDecoration(
                            color: ConsolePalette.of(context).well,
                            border: Border.all(
                              color: ConsolePalette.of(context).railBorder,
                            ),
                            borderRadius: AppDesign.radius,
                          ),
                          child: TextField(
                            controller: _ipCtl,
                            keyboardType: TextInputType.text,
                            style: TextStyle(
                              fontSize: AppDesign.smallLabel,
                              color: ConsolePalette.of(context).text,
                            ),
                            decoration: InputDecoration(
                              isDense: true,
                              border: InputBorder.none,
                              enabledBorder: InputBorder.none,
                              disabledBorder: InputBorder.none,
                              focusedBorder: UnderlineInputBorder(
                                borderSide: BorderSide(
                                  color: ConsolePalette.of(context).accent,
                                ),
                              ),
                              filled: false,
                              contentPadding: EdgeInsets.symmetric(
                                vertical: 12,
                              ),
                              hintText: '192.168.1.120',
                              hintStyle: TextStyle(
                                color: ConsolePalette.of(context).textSubtle,
                              ),
                            ),
                            onSubmitted: (v) {
                              final a = v.trim();
                              if (a.isNotEmpty) {
                                FocusScope.of(context).unfocus();
                                store.probe(a, mixerType: _mixerType);
                              }
                            },
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      _Btn(
                        label: store.probing ? 'Connecting…' : 'Connect',
                        enabled: !store.probing,
                        onTap: () {
                          final a = _ipCtl.text.trim();
                          if (a.isNotEmpty) {
                            FocusScope.of(context).unfocus();
                            store.probe(a, mixerType: _mixerType);
                          }
                        },
                      ),
                    ],
                  ),
                  if (store.probing)
                    Padding(
                      padding: const EdgeInsets.only(top: 8),
                      child: Text(
                        store.connectionProgress,
                        style: TextStyle(
                          fontSize: AppDesign.caption,
                          color: ConsolePalette.of(context).textSecondary,
                        ),
                      ),
                    ),
                  const SizedBox(height: AppDesign.spaceLg),
                  ExpansionTile(
                    title: const Text('Technical details'),
                    subtitle: const Text('Link, simulator, and client status'),
                    tilePadding: EdgeInsets.zero,
                    childrenPadding: EdgeInsets.zero,
                    expansionAnimationStyle: AnimationStyle.noAnimation,
                    children: [
                      _InfoCard(store: store, onOpenDebug: widget.onOpenDebug),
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
}

class _StatusCard extends StatelessWidget {
  final ConnectionStore store;
  const _StatusCard({required this.store});

  @override
  Widget build(BuildContext context) {
    final dot = store.isConnected
        ? ConsolePalette.of(context).meterGreen
        : ConsolePalette.of(context).mute;
    return Container(
      padding: const EdgeInsets.all(AppDesign.spaceMd),
      decoration: BoxDecoration(
        color: ConsolePalette.of(context).panel,
        border: Border.all(
          color: store.isConnected
              ? ConsolePalette.of(context).accent
              : ConsolePalette.of(context).mute,
        ),
        borderRadius: const BorderRadius.all(Radius.circular(10)),
      ),
      child: Row(
        children: [
          Container(
            width: 10,
            height: 10,
            decoration: BoxDecoration(color: dot, shape: BoxShape.circle),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  store.title,
                  style: TextStyle(
                    fontSize: AppDesign.body,
                    fontWeight: FontWeight.w700,
                    color: ConsolePalette.of(context).text,
                  ),
                ),
                Text(
                  store.isOffline
                      ? 'No hardware mixer connected. Mixer controls remain available.'
                      : store.sub,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: AppDesign.caption,
                    color: ConsolePalette.of(context).mutedText,
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _DeviceRow extends StatelessWidget {
  final ConnDevice device;
  final VoidCallback? onConnect;
  final String? unavailableReason;

  const _DeviceRow({
    required this.device,
    required this.onConnect,
    this.unavailableReason,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(bottom: 6),
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
      decoration: BoxDecoration(
        color: ConsolePalette.of(context).panel,
        border: Border.all(
          color: device.connected
              ? ConsolePalette.of(context).accent
              : ConsolePalette.of(context).tileBorder,
        ),
        borderRadius: AppDesign.radius,
      ),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  device.name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: AppDesign.body,
                    fontWeight: FontWeight.w700,
                    color: ConsolePalette.of(context).text,
                  ),
                ),
                Text(
                  device.sub,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: AppDesign.minorText,
                    color: ConsolePalette.of(context).mutedText,
                  ),
                ),
              ],
            ),
          ),
          Text(
            device.connected
                ? 'Connected'
                : device.state.isEmpty
                ? 'Available'
                : device.state,
            textAlign: TextAlign.center,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              fontSize: AppDesign.minorText,
              fontWeight: FontWeight.w700,
              color: device.connected
                  ? ConsolePalette.of(context).meterGreen
                  : ConsolePalette.of(context).textSecondary,
            ),
          ),
          const SizedBox(width: AppDesign.spaceSm),
          if (!device.connected)
            Tooltip(
              message: unavailableReason ?? '',
              child: ConsoleButton(
                label: device.opensBrowser ? 'Open in browser' : 'Connect',
                variant: ConsoleButtonVariant.primary,
                onPressed: onConnect,
              ),
            ),
        ],
      ),
    );
  }
}

class _InfoCard extends StatelessWidget {
  final ConnectionStore store;
  final VoidCallback? onOpenDebug;
  const _InfoCard({required this.store, this.onOpenDebug});

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: ConsolePalette.of(context).panel,
        border: Border.all(color: ConsolePalette.of(context).tileBorder),
        borderRadius: const BorderRadius.all(Radius.circular(10)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _line(context, 'link', store.linkInfo),
          _line(context, 'desk', store.deskInfo),
          _line(
            context,
            'clients',
            '${store.clientCount}${store.writers.isEmpty ? '' : ', ${store.writers.join(',')}'}',
          ),
          const SizedBox(height: 6),
          GestureDetector(
            onTap: store.requestInfo,
            child: Text(
              'REFRESH DESK INFO',
              style: TextStyle(
                fontSize: AppDesign.minorText,
                fontWeight: FontWeight.w700,
                color: ConsolePalette.of(context).accent,
              ),
            ),
          ),
          if (onOpenDebug != null) ...[
            const SizedBox(height: AppDesign.spaceXs),
            GestureDetector(
              onTap: onOpenDebug,
              child: Text(
                'OPEN DEBUG LOG',
                style: TextStyle(
                  fontSize: AppDesign.minorText,
                  fontWeight: FontWeight.w700,
                  color: ConsolePalette.of(context).accent,
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }

  Widget _line(BuildContext context, String k, String v) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 2),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 56,
            child: Text(
              k,
              style: TextStyle(
                fontSize: AppDesign.minorText,
                color: ConsolePalette.of(context).mutedText,
              ),
            ),
          ),
          Expanded(
            child: Text(
              v.isEmpty ? '-' : v,
              style: TextStyle(
                fontSize: AppDesign.minorText,
                color: ConsolePalette.of(context).textSecondary,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _Btn extends StatelessWidget {
  final String label;
  final VoidCallback onTap;
  final bool enabled;
  final bool primary;
  final bool danger;

  const _Btn({
    required this.label,
    required this.onTap,
    this.enabled = true,
    this.primary = false,
    this.danger = false,
  });

  @override
  Widget build(BuildContext context) {
    return ConsoleButton(
      label: label,
      variant: danger
          ? (primary
                ? ConsoleButtonVariant.destructive
                : ConsoleButtonVariant.danger)
          : (primary
                ? ConsoleButtonVariant.primary
                : ConsoleButtonVariant.secondary),
      onPressed: enabled ? onTap : null,
    );
  }
}
