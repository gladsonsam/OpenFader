// Connections start screen: the app front door with a compact recent-mixers box.
// Rows come from recents plus live engine devices. Entering the mixer happens
// only through an explicit user action or a user-initiated connect success.
library;

import 'dart:async';
import 'dart:math' as math;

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
    // The connection card says why a connection failed.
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
  bool _entering = false;

  Future<void> _persistAndEnter(
    String name,
    String addr,
    MixerType mixerType,
  ) async {
    setState(() => _entering = true);
    try {
      await _persistConnection(name, addr, mixerType);
      if (mounted) widget.onEnterMixer();
    } catch (error) {
      if (mounted) setState(() => _entering = false);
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
              final rows = _rows();
              final connecting =
                  _store.probing || _store.connectError != null || _entering;
              return StartFrame(
                footer: _WorkOffline(
                  active: _store.isOffline && !connecting,
                  onTap: _store.isOffline && !connecting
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
                  if (connecting)
                    _ConnectCard(
                      store: _store,
                      onRetry: _retryConnection,
                      onCancel: _cancelConnection,
                    )
                  else ...[
                    _Box(
                      wide: wide,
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
                          ? 'Connections'
                          : 'Recent connections',
                      scanned: _store.lastScan != 'never',
                      refreshing: _store.scanning,
                      error: (_store.scanError?.isEmpty ?? true)
                          ? null
                          : _store.scanError,
                      rows: rows,
                      pending: _pending,
                      onRetry: _store.lastProbe?.isNotEmpty ?? false
                          ? _retryConnection
                          : null,
                      onConnect: _connectRow,
                      onDiscover: _store.scanning ? null : () => _store.scan(),
                      onAdd: _showManualAdd,
                    ),
                    DiscoveryPermissionAction(store: _store),
                    if (widget.drafts case final drafts?)
                      _DraftAction(drafts: drafts, busy: false),
                    if (_store.isConnected &&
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
                ],
              );
            },
          ),
        ),
      ),
    );
  }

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

/// What the connection is doing, or why it was not made.
class _ConnectCard extends StatelessWidget {
  final ConnectionStore store;
  final VoidCallback onRetry;
  final VoidCallback onCancel;
  const _ConnectCard({
    required this.store,
    required this.onRetry,
    required this.onCancel,
  });

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: store.loadProgress,
    builder: (context, at, _) {
      final error = store.connectError;
      final hint = store.progressHint;
      final name = store.targetName;
      final addr = store.lastProbe ?? '';
      return ConsoleProgressCard(
        title: name,
        detail: name == addr ? store.lastMixerType.label : addr,
        step: error != null ? 'Not connected' : at?.label ?? 'Connecting',
        count: error != null ? '' : at?.count ?? '',
        value: at?.fraction,
        message: error ?? hint,
        failed: error != null,
        actions: [
          ConsoleButton(
            label: error != null ? 'Back' : 'Cancel',
            variant: ConsoleButtonVariant.secondary,
            size: ConsoleButtonSize.large,
            onPressed: onCancel,
          ),
          if (error != null || hint.isNotEmpty)
            ConsoleButton(
              label: 'Try again',
              variant: ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.large,
              onPressed: onRetry,
            ),
        ],
      );
    },
  );
}

/// The brand with one card under it. Starting, connecting and the list of
/// mixers share it, so nothing moves from one to the next.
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

class _Box extends StatelessWidget {
  /// Title and buttons of the narrow card.
  static const frameHeight = 152.0;
  final bool wide;
  final double listHeight;
  final String title;
  final bool scanned;
  final bool refreshing;
  final String? error;
  final List<_Row> rows;
  final String? pending;
  final VoidCallback? onRetry;
  final ValueChanged<_Row> onConnect;
  final VoidCallback? onDiscover;
  final VoidCallback onAdd;

  const _Box({
    required this.wide,
    required this.listHeight,
    required this.title,
    required this.scanned,
    required this.refreshing,
    required this.error,
    required this.rows,
    required this.pending,
    required this.onRetry,
    required this.onConnect,
    required this.onDiscover,
    required this.onAdd,
  });

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    return ConstrainedBox(
      constraints: BoxConstraints(maxWidth: wide ? 680 : 560),
      child: Container(
        decoration: BoxDecoration(
          color: palette.chip,
          border: Border.all(color: palette.lineCtl),
          borderRadius: BorderRadius.circular(10),
        ),
        clipBehavior: Clip.antiAlias,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              // The arrow ends where the buttons below it end.
              padding: EdgeInsets.fromLTRB(
                wide ? AppDesign.spaceXl : AppDesign.spaceLg,
                wide ? 20 : AppDesign.spaceMd,
                (wide ? AppDesign.spaceXl : AppDesign.spaceLg) -
                    AppDesign.keyAir,
                wide ? 20 : AppDesign.spaceMd,
              ),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      title,
                      style: AppDesign.type(
                        wide ? 27 : 21,
                        weight: FontWeight.w500,
                        color: palette.text,
                      ),
                    ),
                  ),
                  Tooltip(
                    message:
                        error ??
                        (onRetry == null
                            ? 'Choose a mixer first'
                            : 'Retry connection'),
                    child: ConsoleIconButton(
                      label: 'Retry connection',
                      onPressed: onRetry,
                      child: const Icon(Icons.refresh),
                    ),
                  ),
                ],
              ),
            ),
            Divider(color: palette.line, height: 1),
            if (rows.isEmpty)
              Padding(
                padding: EdgeInsets.symmetric(
                  horizontal: wide ? AppDesign.spaceXl : AppDesign.spaceLg,
                  vertical: wide ? 24 : 18,
                ),
                child: Text(
                  refreshing
                      ? 'Scanning for mixers…'
                      : scanned
                      ? 'No mixers found'
                      : 'No recent mixers',
                  style: AppDesign.type(
                    wide ? 23 : 17,
                    color: palette.mutedText,
                  ),
                ),
              )
            else
              ConstrainedBox(
                constraints: BoxConstraints(maxHeight: listHeight),
                child: ConsoleMoreBelow(
                  surface: palette.chip,
                  child: SingleChildScrollView(
                    child: Column(
                      children: [
                        for (var i = 0; i < rows.length; i++) ...[
                          _DeviceRow(
                            key: ValueKey(rows[i].key),
                            row: rows[i],
                            index: i,
                            wide: wide,
                            busy: pending != null,
                            connecting:
                                pending != null &&
                                (pending == rows[i].addr ||
                                    pending == rows[i].name),
                            onConnect: () => onConnect(rows[i]),
                          ),
                          if (i < rows.length - 1)
                            Divider(color: palette.line, height: 1),
                        ],
                      ],
                    ),
                  ),
                ),
              ),
            Divider(color: palette.line, height: 1),
            _BoxActions(wide: wide, onDiscover: onDiscover, onAdd: onAdd),
          ],
        ),
      ),
    );
  }
}

class _DeviceRow extends StatelessWidget {
  final _Row row;
  final int index;
  final bool wide;
  final bool busy;
  final bool connecting;
  final VoidCallback onConnect;
  const _DeviceRow({
    super.key,
    required this.row,
    required this.index,
    required this.wide,
    required this.busy,
    required this.connecting,
    required this.onConnect,
  });

  // One-shot entrance: the tween always runs 0 -> 1, so poll-loop rebuilds
  // (same end value) never restart a finished animation. The ValueKey on
  // each row keeps element identity stable as rows stream in, and stagger
  // comes from duration only (duration changes don't restart the tween).

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final animationsOff = MediaQuery.disableAnimationsOf(context);
    final ms = (120 + index * 40).clamp(120, 200);
    final primary = row.connected || row.reachable;
    final title = row.name == row.addr && row.mixerType != MixerType.automatic
        ? row.mixerType.label
        : row.name;
    final detail = row.mixerType == MixerType.server
        ? Uri.tryParse(row.addr)?.authority ?? row.addr
        : row.addr;
    final label = connecting
        ? 'Connecting…'
        : row.opensBrowser
        ? 'Open in browser'
        : row.connected
        ? 'Open mixer'
        : 'Connect';
    final content = Padding(
      padding: EdgeInsets.symmetric(
        horizontal: wide ? AppDesign.spaceXl : AppDesign.spaceLg,
        vertical: wide ? 24 : 20,
      ),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: AppDesign.type(
                    wide ? 27 : 21,
                    weight: FontWeight.w500,
                    color: palette.text,
                  ),
                ),
                if (detail != title) ...[
                  SizedBox(height: wide ? 8 : 7),
                  Text(
                    detail,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: AppDesign.type(
                      wide ? 23 : 17,
                      color: palette.mutedText,
                    ),
                  ),
                ],
              ],
            ),
          ),
          const SizedBox(width: 12),
          ConstrainedBox(
            constraints: BoxConstraints(
              minHeight: wide ? 56 : 44,
              minWidth: wide ? 124 : 92,
            ),
            child: Tooltip(
              message: row.unavailableReason ?? '',
              child: ConsoleButton(
                label: label,
                variant: primary
                    ? ConsoleButtonVariant.primary
                    : ConsoleButtonVariant.secondary,
                size: wide ? ConsoleButtonSize.hero : ConsoleButtonSize.large,
                onPressed: busy || connecting || row.unavailableReason != null
                    ? null
                    : onConnect,
              ),
            ),
          ),
        ],
      ),
    );
    if (animationsOff) return content;
    return TweenAnimationBuilder<double>(
      tween: Tween<double>(begin: 0.0, end: 1.0),
      duration: Duration(milliseconds: ms),
      curve: Curves.easeOut,
      builder: (context, value, child) => Opacity(
        opacity: value,
        child: Transform.translate(
          offset: Offset(0, (1 - value) * 8),
          child: child,
        ),
      ),
      child: content,
    );
  }
}

class _BoxActions extends StatelessWidget {
  final bool wide;
  final VoidCallback? onDiscover;
  final VoidCallback onAdd;
  const _BoxActions({
    required this.wide,
    required this.onDiscover,
    required this.onAdd,
  });

  @override
  Widget build(BuildContext context) {
    final size = wide ? ConsoleButtonSize.hero : ConsoleButtonSize.large;
    return Padding(
      padding: EdgeInsets.symmetric(
        horizontal: wide ? AppDesign.spaceXl : AppDesign.spaceLg,
        vertical: wide ? 20 : 12,
      ),
      child: Row(
        children: [
          // The longer label gets more of a narrow row.
          Expanded(
            flex: wide ? 1 : 3,
            child: ConsoleButton(
              label: 'Discover',
              variant: ConsoleButtonVariant.secondary,
              size: size,
              padding: ConsoleButtonPadding.tight,
              leading: const DesignIcon(DesignSymbol.discover, size: 24),
              onPressed: onDiscover,
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            flex: wide ? 1 : 4,
            child: ConsoleButton(
              label: 'Add manually',
              variant: ConsoleButtonVariant.secondary,
              size: size,
              padding: ConsoleButtonPadding.tight,
              leading: const DesignIcon(DesignSymbol.add, size: 24),
              onPressed: onAdd,
            ),
          ),
        ],
      ),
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

class _IconButton extends StatelessWidget {
  final String tooltip;
  final VoidCallback? onTap;
  final Widget child;
  const _IconButton({
    required this.tooltip,
    required this.onTap,
    required this.child,
  });

  @override
  Widget build(BuildContext context) {
    final side =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint
        ? 50.0
        : 44.0;
    return Semantics(
      button: true,
      label: tooltip,
      child: Tooltip(
        message: tooltip,
        child: SizedBox(
          width: side,
          height: side,
          child: InkWell(
            borderRadius: BorderRadius.circular(8),
            onTap: onTap,
            child: Center(child: child),
          ),
        ),
      ),
    );
  }
}

class _Dialog extends StatelessWidget {
  final String title;
  final Widget child;
  const _Dialog({required this.title, required this.child});

  @override
  Widget build(BuildContext context) => Dialog(
    backgroundColor: ConsolePalette.of(context).chip,
    shape: RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(10),
      side: BorderSide(color: ConsolePalette.of(context).lineCtl),
    ),
    child: ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 480),
      child: SingleChildScrollView(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(
            0,
            AppDesign.spaceXl - AppDesign.keyAir,
            0,
            AppDesign.spaceXl,
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: const EdgeInsets.only(
                  left: AppDesign.spaceXl,
                  right: AppDesign.spaceXl - AppDesign.keyAir,
                ),
                child: Row(
                  children: [
                    Expanded(
                      child: Text(
                        title,
                        style: AppDesign.type(
                          AppDesign.entryValue,
                          weight: FontWeight.w600,
                          color: ConsolePalette.of(context).text,
                        ),
                      ),
                    ),
                    _IconButton(
                      tooltip: 'Close',
                      onTap: () => Navigator.pop(context),
                      child: Icon(
                        Icons.close,
                        size: 24,
                        color: ConsolePalette.of(context).mutedText,
                      ),
                    ),
                  ],
                ),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(
                  AppDesign.spaceXl,
                  AppDesign.spaceSm,
                  AppDesign.spaceXl,
                  0,
                ),
                child: child,
              ),
            ],
          ),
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
  String? _error;
  MixerType _mixerType = MixerType.automatic;

  @override
  void dispose() {
    _addr.dispose();
    _name.dispose();
    super.dispose();
  }

  void _submit() {
    final addr = _addr.text.trim();
    if (JoinLink.matches(addr)) {
      Navigator.pop(context);
      openedJoinLink.value = addr;
      return;
    }
    if (_mixerType == MixerType.server) {
      if (addr.isEmpty) {
        setState(() => _error = 'Enter the server IP address or hostname.');
        return;
      }
      Navigator.pop(context);
      widget.onConnectServer?.call(addr);
      return;
    }
    if (!_validHost(addr)) {
      setState(() => _error = 'Enter a valid IP address or hostname.');
      return;
    }
    widget.onSubmit(addr, _name.text.trim(), _mixerType);
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    final palette = ConsolePalette.of(context);
    final border = OutlineInputBorder(
      borderRadius: AppDesign.actionCorners,
      borderSide: BorderSide(color: palette.lineCtl),
    );
    final decoration = InputDecoration(
      constraints: const BoxConstraints(minHeight: AppDesign.touchTarget),
      filled: true,
      fillColor: palette.well,
      border: border,
      enabledBorder: border,
      focusedBorder: OutlineInputBorder(
        borderRadius: AppDesign.actionCorners,
        borderSide: BorderSide(color: palette.accent),
      ),
      contentPadding: AppDesign.fieldPadding,
    );
    return _Dialog(
      title: 'Add mixer manually',
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          MixerTypeField(
            value: _mixerType,
            includeServer: widget.onConnectServer != null,
            onChanged: (type) => setState(() {
              _mixerType = type;
              _error = null;
            }),
          ),
          const SizedBox(height: AppDesign.spaceMd),
          const ConsoleText(
            'Address or join link',
            role: ConsoleTextRole.controlLabel,
            tone: ConsoleTextTone.muted,
          ),
          const SizedBox(height: AppDesign.spaceXs),
          TextField(
            controller: _addr,
            maxLines: 1,
            keyboardType: TextInputType.url,
            autocorrect: false,
            style: consoleTextStyle(context, ConsoleTextRole.controlLabel),
            decoration: decoration,
            onChanged: (_) {
              if (_error != null) setState(() => _error = null);
            },
            onSubmitted: (_) => _submit(),
          ),
          const SizedBox(height: AppDesign.spaceXs),
          // Its line is kept, so nothing moves when it comes or goes.
          Semantics(
            liveRegion: true,
            child: ConsoleText(
              _error ?? '',
              role: ConsoleTextRole.body,
              tone: ConsoleTextTone.danger,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          const SizedBox(height: AppDesign.spaceXs),
          if (_mixerType != MixerType.server) ...[
            const ConsoleText(
              'Name (optional)',
              role: ConsoleTextRole.controlLabel,
              tone: ConsoleTextTone.muted,
            ),
            const SizedBox(height: AppDesign.spaceXs),
            TextField(
              controller: _name,
              style: consoleTextStyle(context, ConsoleTextRole.controlLabel),
              decoration: decoration,
              onSubmitted: (_) => _submit(),
            ),
          ],
          const SizedBox(height: 18),
          SizedBox(
            height: 52,
            child: ConsoleButton(
              label: 'Add mixer',
              variant: ConsoleButtonVariant.primary,
              size: ConsoleButtonSize.large,
              onPressed: _submit,
            ),
          ),
        ],
      ),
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
