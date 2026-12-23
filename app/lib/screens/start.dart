// Connections start screen: the app front door with a compact recent-mixers box.
// Rows come from recents plus live engine devices. Entering the mixer happens
// only through an explicit user action or a user-initiated connect success.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../core/join_link.dart';
import '../core/mix_draft.dart';
import '../mixer/components/mix_draft.dart';
import '../ui/console.dart';
import '../settings/prefs.dart';
import '../settings/recents.dart';
import 'connection.dart';

class ConnectionsStartScreen extends StatefulWidget {
  final ConnectionStore store;
  final VoidCallback onSettings;
  final VoidCallback onHelp;

  /// Shows a code for another device. Null where this one is no host.
  final VoidCallback? onAddDevice;

  /// Row connected / already-connected tapped, or Work offline chosen.
  final VoidCallback onEnterMixer;

  /// Work offline chosen: the owner connects the demo desk, then enters.
  final VoidCallback onWorkOffline;
  final VoidCallback? onOpenSceneFile;
  final MixDraftStore? drafts;
  final ValueChanged<String>? onConnectServer;
  final ValueChanged<String>? onOpenBrowser;
  final String? serverError;

  /// The server that is being connected.
  final String? openingServer;

  const ConnectionsStartScreen({
    super.key,
    required this.store,
    required this.onSettings,
    required this.onHelp,
    required this.onEnterMixer,
    required this.onWorkOffline,
    this.onAddDevice,
    this.onOpenSceneFile,
    this.drafts,
    this.onConnectServer,
    this.onOpenBrowser,
    this.serverError,
    this.openingServer,
  });

  @override
  State<ConnectionsStartScreen> createState() => _ConnectionsStartState();
}

class _Row {
  final String key;
  final String name;
  final String addr;
  final bool discovered;
  final bool connected;
  final bool reachable;
  final MixerType mixerType;
  final String? unavailableReason;
  final bool opensBrowser;
  const _Row({
    required this.key,
    required this.name,
    required this.addr,
    required this.discovered,
    required this.connected,
    required this.reachable,
    this.mixerType = MixerType.automatic,
    this.unavailableReason,
    this.opensBrowser = false,
  });
}

class _ConnectionsStartState extends State<ConnectionsStartScreen> {
  RecentMixers get _recentsBox => RecentMixers.instance;
  PrefsService get _prefs => PrefsService.instance;

  String? _pending;
  String? _pendingName;
  MixerType _pendingType = MixerType.automatic;
  String? _lastError;
  bool _scannedOnce = false;

  @override
  void initState() {
    super.initState();
    widget.store.addListener(_onStore);
    RecentMixers.ensureLoaded();
    PrefsService.ensureInitialized();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _scannedOnce) return;
      _scannedOnce = true;
      if (widget.serverError?.isNotEmpty == true) {
        _showFeedback(widget.serverError!);
      }
      if (_prefs.autoFind) unawaited(widget.store.scanIfAllowed());
    });
  }

  @override
  void didUpdateWidget(ConnectionsStartScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.serverError != oldWidget.serverError &&
        widget.serverError?.isNotEmpty == true) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _showFeedback(widget.serverError!);
      });
    }
  }

  @override
  void dispose() {
    widget.store.removeListener(_onStore);
    _serverProgress.dispose();
    super.dispose();
  }

  ConnectionStore get _store => widget.store;

  void _showFeedback(String msg) {
    if (!mounted) return;
    showConsoleFeedback(context, msg);
  }

  List<_Row> _rows() {
    final devices = _store.devices;
    final byHost = <String, ConnDevice>{};
    for (final d in devices) {
      final host = _store.hostOf(d.id);
      if (host.isNotEmpty) byHost[_store.canonicalHost(host)] = d;
    }
    final seen = <String>{};
    final rows = <_Row>[];
    for (final r in _recentsBox.items) {
      seen.add(_store.canonicalHost(r.addr));
      final isServer = r.driver == MixerType.server.driver;
      final d = isServer ? null : byHost[_store.canonicalHost(r.addr)];
      final savedName = r.name.trim();
      final name = savedName.isEmpty || savedName == r.addr
          ? d?.name.trim() ?? ''
          : savedName;
      rows.add(
        _Row(
          key: 'recent:${r.addr}',
          name: name.isEmpty ? r.addr : name,
          addr: r.addr,
          mixerType: r.driver == 'auto' && d != null
              ? d.mixerType
              : MixerType.fromDriver(r.driver),
          discovered: false,
          connected:
              !isServer &&
              (d?.connected ??
                  (_store.isConnected &&
                      _store.connectedHost == _store.canonicalHost(r.addr))),
          reachable:
              _store.checkStatusOf(r.addr) == 'available' ||
              (_store.checkStatusOf(r.addr) == null && d != null),
          unavailableReason: isServer && widget.onConnectServer == null
              ? 'Leave the current server in Settings before connecting to another.'
              : null,
        ),
      );
    }
    for (final d in devices) {
      final host = _store.hostOf(d.id);
      if (host.isEmpty || seen.contains(_store.canonicalHost(host))) continue;
      seen.add(_store.canonicalHost(host));
      rows.add(
        _Row(
          key: 'dev:${d.id}',
          name: d.name.isEmpty ? host : d.name,
          addr: host,
          mixerType: d.mixerType,
          opensBrowser: d.opensBrowser,
          discovered: true,
          connected: d.connected,
          reachable: true,
          unavailableReason:
              !d.opensBrowser &&
                  d.mixerType == MixerType.server &&
                  widget.onConnectServer == null
              ? 'Leave the current server in Settings before connecting to another.'
              : null,
        ),
      );
    }
    return rows;
  }

  void _onStore() {
    if (!mounted) return;
    final err = _store.scanError;
    if (err == null || err.isEmpty) _lastError = null;
    // The list says why a connection failed.
    if (_store.connectError != null) {
      _pending = null;
      _pendingName = null;
    }
    if (_store.probing || _store.connectError != null) _lastError = err;
    if (err != null && err.isNotEmpty && err != _lastError) {
      _lastError = err;
      _showFeedback(err);
    }
    final probing = _store.probing;
    if (_pending != null && !probing) {
      final addr = _pending!;
      final name = _pendingName ?? addr;
      if (_reached(addr)) {
        _pending = null;
        _pendingName = null;
        unawaited(_persistAndEnter(name, addr, _pendingType));
        return;
      }
    }
    setState(() {});
  }

  bool _reached(String addr) =>
      _store.connectedHost == _store.canonicalHost(addr) ||
      (addr.startsWith('id:') &&
          _store.devices.any((d) => d.connected && 'id:${d.id}' == addr));

  /// Connected, and the mixer opens next. The list does not come back.
  bool get _entering => _entered != null;
  String? _entered;

  Future<void> _persistAndEnter(
    String name,
    String addr,
    MixerType mixerType,
  ) async {
    setState(() => _entered = addr);
    try {
      await _persistConnection(name, addr, mixerType);
      if (mounted) widget.onEnterMixer();
    } catch (error) {
      if (mounted) setState(() => _entered = null);
      _showFeedback(
        'Connected, but this mixer could not be saved: $error. Tap Open mixer to continue.',
      );
    }
  }

  Future<void> _persistConnection(
    String name,
    String addr,
    MixerType mixerType,
  ) async {
    if (addr.isEmpty || addr.startsWith('id:')) return;
    await RecentMixers.instance.remember(name, addr, driver: mixerType.driver);
  }

  void _connectRow(_Row row) {
    if (_store.probing) return;
    if (row.unavailableReason != null) {
      _showFeedback(row.unavailableReason!);
      return;
    }
    if (row.opensBrowser) {
      widget.onOpenBrowser?.call(row.addr);
      return;
    }
    if (row.mixerType == MixerType.server) {
      widget.onConnectServer?.call(row.addr);
      return;
    }
    _pendingType = row.mixerType;
    if (row.connected) {
      widget.onEnterMixer();
      return;
    }
    final host = row.addr;
    if (host.isEmpty) {
      // Devices without an IP connect by id and enter when the link reports it.
      _pending = 'id:${row.key}';
      _pendingName = row.name;
      _store.connectDevice(_deviceIdFor(row));
      _showFeedback('Connecting to ${row.name}…');
      return;
    }
    _pending = host;
    _pendingName = row.name;
    _store.probe(host, mixerType: row.mixerType, name: row.name);
  }

  String _deviceIdFor(_Row row) {
    for (final d in _store.devices) {
      if (_store.hostOf(d.id) == row.addr && row.addr.isNotEmpty) return d.id;
    }
    return '';
  }

  @override
  Widget build(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Scaffold(
      backgroundColor: ConsolePalette.of(context).background,
      body: SafeArea(
        child: LayoutBuilder(
          builder: (context, area) => ListenableBuilder(
            listenable: Listenable.merge([
              widget.store,
              RecentMixers.instance,
              PrefsService.instance,
            ]),
            builder: (context, _) {
              // The mixer in use comes first.
              final rows = _rows();
              final server = widget.openingServer;
              final busy = _store.probing || _entering || server != null;
              // It keeps its place until it opens.
              if (!busy) {
                rows.insertAll(0, [
                  for (final row in [...rows])
                    if (row.connected && rows.remove(row)) row,
                ]);
              }
              final target = _target();
              final host = _store.canonicalHost(target ?? '');
              bool aimed(_Row row) =>
                  row.addr == target || _store.canonicalHost(row.addr) == host;
              // One that was typed in has a row from the start.
              if (target != null && !rows.any(aimed)) {
                rows.insert(
                  0,
                  _Row(
                    key: 'target',
                    name: _store.targetName,
                    addr: target,
                    mixerType: _store.lastMixerType,
                    discovered: false,
                    connected: false,
                    reachable: false,
                  ),
                );
              }
              return StartFrame(
                footer: _WorkOffline(
                  active: _store.isOffline && !busy,
                  onTap: _store.isOffline && !busy
                      ? widget.onEnterMixer
                      : widget.onWorkOffline,
                ),
                corner: [
                  if (widget.onAddDevice case final add?)
                    _CornerIcon(
                      tooltip: 'Add a device',
                      onTap: add,
                      child: Icon(
                        Icons.qr_code_2,
                        size: 28,
                        color: ConsolePalette.of(context).mutedText,
                      ),
                    ),
                  if (widget.onOpenSceneFile case final open?)
                    _CornerIcon(
                      tooltip: 'Open scene or preset',
                      onTap: open,
                      child: Icon(
                        Icons.folder_open_outlined,
                        size: 28,
                        color: ConsolePalette.of(context).mutedText,
                      ),
                    ),
                  _CornerIcon(
                    tooltip: 'Connection help',
                    onTap: widget.onHelp,
                    child: const DesignIcon(DesignSymbol.help, size: 28),
                  ),
                  _CornerIcon(
                    tooltip: 'Settings',
                    onTap: widget.onSettings,
                    child: const DesignIcon(DesignSymbol.settings, size: 28),
                  ),
                ],
                children: [
                  _Box(
                    // On a phone on its side the whole card stays in view.
                    listHeight:
                        AppDesign.landscapePhone(MediaQuery.sizeOf(context))
                        ? math.max(
                            AppDesign.touchTarget * 2,
                            area.maxHeight -
                                AppDesign.touchTarget -
                                2 * AppDesign.spaceSm -
                                _Box.frameHeight,
                          )
                        : wide
                        ? 460
                        : 370,
                    title: rows.any((r) => r.discovered)
                        ? 'Mixers'
                        : 'Recent mixers',
                    target: target == null
                        ? null
                        : (
                            row: rows.firstWhere(aimed).key,
                            progress: _store.connectError == null
                                ? server != null
                                      ? _serverProgress
                                      : _store.opening
                                : null,
                          ),
                    message: _store.connectError ?? _store.progressHint,
                    failed: _store.connectError != null,
                    onCancel: _entering || server != null
                        ? null
                        : _cancelConnection,
                    scanned: _store.lastScan != 'never',
                    refreshing: _store.scanning,
                    rows: rows,
                    pending: busy,
                    onRetry: _store.lastProbe?.isNotEmpty ?? false
                        ? _retryConnection
                        : null,
                    onConnect: _connectRow,
                    onDiscover: _store.scan,
                    onAdd: _showManualAdd,
                  ),
                  DiscoveryPermissionAction(store: _store),
                  if (widget.drafts case final drafts?)
                    _DraftAction(drafts: drafts, busy: false),
                  if (!busy &&
                      _store.isConnected &&
                      !_store.isOffline &&
                      !rows.any((row) => row.connected)) ...[
                    const SizedBox(height: AppDesign.spaceMd),
                    ConsoleButton(
                      label: 'Open mixer',
                      variant: ConsoleButtonVariant.primary,
                      onPressed: widget.onEnterMixer,
                    ),
                  ],
                ],
              );
            },
          ),
        ),
      ),
    );
  }

  /// The mixer that is being connected, or the one that did not answer.
  String? _target() =>
      _store.probing || _store.connectError != null || _entering
      ? _entered ?? _store.lastProbe
      : widget.openingServer;

  /// A server tells no steps, only that it is on its way.
  final _serverProgress = ValueNotifier(.2);

  void _retryConnection() {
    if (_store.lastProbe == null) return;
    _pending = _store.lastProbe;
    _pendingName = _store.targetName;
    _pendingType = _store.lastMixerType;
    unawaited(_store.retryProbe());
  }

  void _cancelConnection() {
    _pending = null;
    _pendingName = null;
    if (_store.probing) {
      _store.cancelProbe();
    } else {
      _store.dismissConnectError();
    }
  }

  void _showManualAdd() {
    if (_store.probing) return;
    showConsoleDialog<void>(
      context,
      builder: (context) => _ManualAddDialog(
        onConnectServer: widget.onConnectServer,
        onSubmit: (addr, name, mixerType) {
          if (_store.probing) return;
          _pendingType = mixerType;
          _pending = addr;
          _pendingName = name.isEmpty ? addr : name;
          _store.probe(addr, mixerType: mixerType, name: name);
        },
      ),
    );
  }
}

/// The brand with one card under it, in the same place for each card.
class StartFrame extends StatelessWidget {
  final List<Widget> children;
  final Widget? footer;
  final List<Widget> corner;

  /// Height of the brand with a usual card, to center both.
  static const _content = 400.0;
  static const _wideContent = 460.0;

  const StartFrame({
    super.key,
    required this.children,
    this.footer,
    this.corner = const [],
  });

  @override
  Widget build(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    // A phone on its side has room for the card or the brand, not both.
    final short = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
    final footerHeight = short
        ? AppDesign.touchTarget
        : wide
        ? 112.0
        : 100.0;
    return LayoutBuilder(
      builder: (context, window) => Stack(
        children: [
          Column(
            children: [
              Expanded(
                child: LayoutBuilder(
                  builder: (context, box) {
                    final content = Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        if (!short) ...[
                          _Brand(wide: wide),
                          SizedBox(height: wide ? 56 : 36),
                        ],
                        ...children,
                      ],
                    );
                    if (short) {
                      return Center(
                        child: ConsoleMoreBelow(
                          surface: ConsolePalette.of(context).background,
                          child: SingleChildScrollView(
                            padding: const EdgeInsets.all(AppDesign.spaceSm),
                            child: content,
                          ),
                        ),
                      );
                    }
                    // The place of the brand depends on the window alone, not
                    // on how much is under it.
                    final room =
                        box.maxHeight - (wide ? _wideContent : _content);
                    return Align(
                      alignment: Alignment.topCenter,
                      child: SingleChildScrollView(
                        padding: EdgeInsets.fromLTRB(
                          wide ? 32 : 24,
                          math.max(wide ? 60 : 72, room / 2),
                          wide ? 32 : 24,
                          wide ? 40 : 20,
                        ),
                        child: content,
                      ),
                    );
                  },
                ),
              ),
              SizedBox(
                // A window can be lower than this while it opens or is resized.
                height: math.min(footerHeight, window.maxHeight),
                child: Center(child: footer),
              ),
            ],
          ),
          Positioned(
            top: wide ? 32 : 18,
            right: wide ? 40 : AppDesign.spaceLg,
            child: Flex(
              direction: short ? Axis.vertical : Axis.horizontal,
              mainAxisSize: MainAxisSize.min,
              spacing: wide ? 12 : 6,
              children: corner,
            ),
          ),
        ],
      ),
    );
  }
}

class _Brand extends StatelessWidget {
  final bool wide;
  const _Brand({required this.wide});

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    children: [
      BrandLogo(size: wide ? 76 : 50, semanticsLabel: 'OpenFader logo'),
      SizedBox(width: wide ? 24 : 16),
      Text(
        'OpenFader',
        style: AppDesign.type(
          wide ? 48 : 34,
          weight: FontWeight.w600,
          color: ConsolePalette.of(context).text,
        ),
      ),
    ],
  );
}

/// The list of mixers, with the search in its title and the way to add one
/// at its end.
class _Box extends StatelessWidget {
  /// All but the list, with room for large targets.
  static const frameHeight = AppDesign.controlHeight * 2 + AppDesign.spaceXs;
  final double listHeight;
  final String title;
  final bool scanned;
  final bool refreshing;
  final List<_Row> rows;

  /// Nothing else can be connected now.
  final bool pending;

  /// The row of the mixer that was asked for, and how far it is. Without a
  /// progress it did not answer.
  final ({String row, ValueListenable<double>? progress})? target;

  /// Why it takes long, or why it failed.
  final String message;
  final bool failed;
  final VoidCallback? onCancel;
  final VoidCallback? onRetry;
  final ValueChanged<_Row> onConnect;
  final VoidCallback onDiscover;
  final VoidCallback onAdd;

  const _Box({
    required this.listHeight,
    required this.title,
    required this.scanned,
    required this.refreshing,
    required this.rows,
    required this.pending,
    required this.target,
    required this.message,
    required this.failed,
    required this.onCancel,
    required this.onRetry,
    required this.onConnect,
    required this.onDiscover,
    required this.onAdd,
  });

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: AppDesign.dialogMaxWidth),
    child: ConsoleSections(
      children: [
        MixerListTitle(
          title: title,
          searching: refreshing,
          onSearch: onDiscover,
          // The row of the mixer has it then.
          action: onRetry == null || target != null
              ? null
              : ConsoleKey(
                  label: 'Retry connection',
                  section: true,
                  width: AppDesign.touchTarget + AppDesign.spaceSm,
                  glyph: const Icon(Icons.refresh, size: AppDesign.iconSize),
                  onPressed: onRetry,
                ),
        ),
        if (rows.isEmpty)
          Container(
            height: MixerRow.heightOf(context),
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            alignment: Alignment.centerLeft,
            child: ConsoleText(
              refreshing
                  ? 'Searching…'
                  : scanned
                  ? 'No mixers found'
                  : 'No recent mixers',
              tone: ConsoleTextTone.muted,
            ),
          )
        else
          ConstrainedBox(
            constraints: BoxConstraints(maxHeight: listHeight),
            child: ConsoleMoreBelow(
              surface: ConsolePalette.of(context).well,
              child: SingleChildScrollView(
                child: ConsoleSectionColumn(
                  children: [for (final row in rows) _mixer(row)],
                ),
              ),
            ),
          ),
        if (message.isNotEmpty)
          Container(
            width: double.infinity,
            color: ConsolePalette.of(context).rowSurface,
            padding: const EdgeInsets.all(AppDesign.spaceMd),
            child: Semantics(
              liveRegion: true,
              child: ConsoleText(
                message,
                tone: failed ? ConsoleTextTone.normal : ConsoleTextTone.muted,
              ),
            ),
          ),
        ConsoleKey(
          label: 'Add manually',
          icon: Icons.add,
          section: true,
          onPressed: onAdd,
        ),
      ],
    ),
  );

  Widget _mixer(_Row row) {
    final name = row.name == row.addr && row.mixerType != MixerType.automatic
        ? row.mixerType.label
        : row.name;
    final detail = row.mixerType == MixerType.server
        ? Uri.tryParse(row.addr)?.authority ?? row.addr
        : row.addr;
    if (target case final target? when target.row == row.key) {
      final failed = target.progress == null;
      return MixerRow(
        key: ValueKey(row.key),
        name: name,
        detail: failed ? 'Not connected' : 'Connecting',
        reachable: !failed && row.reachable,
        progress: target.progress,
        action: failed ? 'Try again' : 'Cancel',
        onAction: failed ? onRetry : onCancel,
        unavailableReason: 'Opening the mixer.',
      );
    }
    return MixerRow(
      key: ValueKey(row.key),
      name: name,
      detail: detail == name ? '' : detail,
      current: row.connected,
      reachable: row.connected || row.reachable,
      action: row.opensBrowser
          ? 'Browser'
          : row.connected
          ? 'Open mixer'
          : 'Connect',
      onAction: pending || row.unavailableReason != null
          ? null
          : () => onConnect(row),
      unavailableReason: row.unavailableReason ?? 'Connecting…',
    );
  }
}

class _WorkOffline extends StatelessWidget {
  final VoidCallback onTap;
  final bool active;
  const _WorkOffline({required this.onTap, this.active = false});

  @override
  Widget build(BuildContext context) => ConsoleButton(
    label: active ? 'Open offline mixer' : 'Work offline',
    variant: ConsoleButtonVariant.quiet,
    size: MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint
        ? ConsoleButtonSize.hero
        : ConsoleButtonSize.large,
    trailing: const _ChevronGlyph(),
    onPressed: onTap,
  );
}

class _ChevronGlyph extends StatelessWidget {
  const _ChevronGlyph();
  @override
  Widget build(BuildContext context) => Icon(
    Icons.chevron_right,
    size: 22,
    color: ConsolePalette.of(context).mutedText,
  );
}

class _CornerIcon extends StatelessWidget {
  final String tooltip;
  final VoidCallback onTap;
  final Widget child;
  const _CornerIcon({
    required this.tooltip,
    required this.onTap,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: tooltip,
    child: Tooltip(
      message: tooltip,
      child: SizedBox(
        width: 44,
        height: 44,
        child: InkWell(
          borderRadius: BorderRadius.circular(28),
          onTap: onTap,
          child: Center(child: child),
        ),
      ),
    ),
  );
}

bool _validHost(String v) {
  final ip = RegExp(r'^(?:\d{1,3}\.){3}\d{1,3}$').hasMatch(v);
  if (ip) {
    return v.split('.').every((p) {
      final n = int.tryParse(p);
      return n != null && n <= 255;
    });
  }
  return RegExp(r'^[a-zA-Z0-9](?:[a-zA-Z0-9.-]*[a-zA-Z0-9])?$').hasMatch(v);
}

class _ManualAddDialog extends StatefulWidget {
  final void Function(String addr, String name, MixerType mixerType) onSubmit;
  final ValueChanged<String>? onConnectServer;
  const _ManualAddDialog({required this.onSubmit, this.onConnectServer});

  @override
  State<_ManualAddDialog> createState() => _ManualAddDialogState();
}

class _ManualAddDialogState extends State<_ManualAddDialog> {
  final _addr = TextEditingController();
  final _name = TextEditingController();
  MixerType _mixerType = MixerType.automatic;

  /// Why this cannot be added yet. Told when the key is used, over the dialog,
  /// so nothing in it moves.
  String? get _problem {
    final addr = _addr.text.trim();
    if (addr.isEmpty) return 'Enter an address first.';
    if (JoinLink.matches(addr) || _mixerType == MixerType.server) return null;
    return _validHost(addr) ? null : 'This is not an address or a name.';
  }

  @override
  void dispose() {
    _addr.dispose();
    _name.dispose();
    super.dispose();
  }

  void _submit() {
    if (_problem case final problem?) {
      showConsoleNotice(
        context,
        ConsoleNotice(problem, icon: Icons.block, problem: true),
      );
      return;
    }
    final addr = _addr.text.trim();
    if (JoinLink.matches(addr)) {
      Navigator.pop(context);
      openedJoinLink.value = addr;
      return;
    }
    if (_mixerType == MixerType.server) {
      Navigator.pop(context);
      widget.onConnectServer?.call(addr);
      return;
    }
    widget.onSubmit(addr, _name.text.trim(), _mixerType);
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    void submit(String _) => _submit();
    return ConsolePanelDialog(
      title: 'Add mixer',
      sections: [
        // Scrolls where a keyboard leaves too little room.
        Flexible(
          child: SingleChildScrollView(
            child: ConsoleSectionColumn(
              children: [
                MixerTypeRow(
                  value: _mixerType,
                  includeServer: widget.onConnectServer != null,
                  onChanged: (type) => setState(() => _mixerType = type),
                ),
                ConsoleFieldRow(
                  label: 'Address',
                  hint: 'IP, name or join link',
                  controller: _addr,
                  keyboardType: TextInputType.url,
                  onSubmitted: submit,
                ),
                if (_mixerType != MixerType.server)
                  ConsoleFieldRow(
                    label: 'Name',
                    hint: 'Optional',
                    controller: _name,
                    onSubmitted: submit,
                  ),
              ],
            ),
          ),
        ),
        ValueListenableBuilder(
          valueListenable: _addr,
          builder: (context, _, _) => ConsoleKey(
            label: 'Add mixer',
            section: true,
            onPressed: _problem == null ? _submit : null,
            unavailableReason: _problem,
          ),
        ),
      ],
    );
  }
}

class _DraftAction extends StatelessWidget {
  final MixDraftStore drafts;
  final bool busy;
  const _DraftAction({required this.drafts, required this.busy});

  @override
  Widget build(BuildContext context) => ValueListenableBuilder<MixDraftState>(
    valueListenable: drafts.mixDraft,
    builder: (context, state, _) =>
        state.draft == null && state.storageError == null
        ? const SizedBox.shrink()
        : Padding(
            padding: const EdgeInsets.only(top: AppDesign.spaceMd),
            child: ConsoleButton(
              label: 'Open draft',
              icon: Icons.edit_note_outlined,
              onPressed: busy || state.busy
                  ? null
                  : () => showMixDraft(context, drafts),
            ),
          ),
  );
}
