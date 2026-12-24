// Connections start screen: the app front door with a compact recent-mixers box.
// Rows come from recents plus live engine devices. Entering the mixer happens
// only through an explicit user action or a user-initiated connect success.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:material_ui/material_ui.dart';

import '../core/mix_draft.dart';
import '../core/model_names.dart';
import '../mixer/components/mix_draft.dart';
import '../ui/console.dart';
import '../settings/prefs.dart';
import '../settings/recents.dart';
import 'connection.dart';
import 'connection_box.dart';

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

  /// Make a show for a mixer that is not here. Gets the key that asks.
  final ValueChanged<BuildContext>? onPrepare;
  final MixDraftStore? drafts;
  final ValueChanged<String>? onConnectServer;
  final ValueChanged<String>? onOpenBrowser;
  final String? serverError;

  /// The server that is being connected.
  final String? openingServer;

  /// Gives that up.
  final VoidCallback? onCancelServer;

  const ConnectionsStartScreen({
    super.key,
    required this.store,
    required this.onSettings,
    required this.onHelp,
    required this.onEnterMixer,
    required this.onWorkOffline,
    this.onAddDevice,
    this.onOpenSceneFile,
    this.onPrepare,
    this.drafts,
    this.onConnectServer,
    this.onOpenBrowser,
    this.serverError,
    this.openingServer,
    this.onCancelServer,
  });

  @override
  State<ConnectionsStartScreen> createState() => _ConnectionsStartState();
}

class _Row {
  final String key;
  final String name;
  final String addr;
  final String model;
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
    this.model = '',
    required this.discovered,
    required this.connected,
    required this.reachable,
    this.mixerType = MixerType.automatic,
    this.unavailableReason,
    this.opensBrowser = false,
  });
}

/// The row of the mixer that was asked for, and how far it is. Without a
/// progress it did not answer.
typedef _Aim = ({String row, ValueListenable<double>? progress});

class _ConnectionsStartState extends State<ConnectionsStartScreen> {
  RecentMixers get _recentsBox => RecentMixers.instance;
  PrefsService get _prefs => PrefsService.instance;

  String? _pending;
  String? _pendingName;
  MixerType _pendingType = MixerType.automatic;
  String? _lastError;
  bool _scannedOnce = false;

  /// The search was started here, so why it failed is told.
  bool _asked = false;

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
      final name = r.title == r.addr ? d?.name.trim() ?? '' : r.title;
      rows.add(
        _Row(
          key: 'recent:${r.addr}',
          name: name.isEmpty ? r.addr : name,
          addr: r.addr,
          model: r.model.isEmpty ? d?.model ?? '' : r.model,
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
              ? 'Disconnect the computer in Settings first.'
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
          model: d.model,
          mixerType: d.mixerType,
          opensBrowser: d.opensBrowser,
          discovered: true,
          connected: d.connected,
          reachable: true,
          unavailableReason:
              !d.opensBrowser &&
                  d.mixerType == MixerType.server &&
                  widget.onConnectServer == null
              ? 'Disconnect the computer in Settings first.'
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
    if (_store.connectError case final failure?) {
      // Told once, to who asked for it. The row says that it is not connected.
      if (_pending != null) _showFeedback(failure);
      _pending = null;
      _pendingName = null;
    }
    if (_store.probing || _store.connectError != null) _lastError = err;
    if (err != null && err.isNotEmpty && err != _lastError) {
      _lastError = err;
      if (_asked) _showFeedback(err);
      _asked = false;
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
        'Connected, but the mixer could not be saved here. Tap Open mixer.',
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
    return Scaffold(
      backgroundColor: ConsolePalette.of(context).background,
      body: SafeArea(
        child: ListenableBuilder(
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
            // One that is in use without being in a list.
            if (!busy &&
                target == null &&
                _store.isConnected &&
                !_store.isOffline &&
                !rows.any((row) => row.connected)) {
              rows.insert(
                0,
                _Row(
                  key: 'current',
                  name: _store.title,
                  addr: _store.connectedHost,
                  discovered: false,
                  connected: true,
                  reachable: true,
                ),
              );
            }
            final aim = target == null
                ? null
                : (
                    row: rows.firstWhere(aimed).key,
                    progress: _store.connectError == null
                        ? server != null
                              ? _serverProgress
                              : _store.opening
                        : null,
                  );
            final failed = _store.connectError != null;
            final (none, hint) = noMixers(_store);
            return StartFrame(
              corner: _MoreKey(
                onSettings: widget.onSettings,
                onHelp: widget.onHelp,
                onAddDevice: widget.onAddDevice,
                onOpenFile: widget.onOpenSceneFile,
                onPrepare: busy ? null : widget.onPrepare,
                drafts: widget.drafts,
              ),
              footer: ConsoleButton(
                label: 'Work offline',
                variant: ConsoleButtonVariant.quiet,
                size: ConnectionSizes.of(context).button,
                trailing: Icon(
                  Icons.chevron_right,
                  size: AppDesign.iconSize,
                  color: ConsolePalette.of(context).mutedText,
                ),
                onPressed: _store.isOffline && !_store.showOpen && !busy
                    ? widget.onEnterMixer
                    : widget.onWorkOffline,
              ),
              children: [
                ConnectionBox(
                  title: rows.any((row) => row.discovered)
                      ? 'Connections'
                      : 'Recent connections',
                  empty: rows.isNotEmpty
                      ? ''
                      : _store.scanning
                      ? 'Scanning for mixers…'
                      : '$none. $hint.',
                  rows: [for (final row in rows) _mixer(row, aim, busy)],
                  onRefresh: busy || _store.scanning
                      ? null
                      : failed
                      ? _retryConnection
                      : _discover,
                  onDiscover: busy || _store.scanning ? null : _discover,
                  onAdd: busy ? null : _showManualAdd,
                ),
                if (_store.networkSettingsHelp)
                  ConsoleButton(
                    label: 'Allow network access',
                    size: ConnectionSizes.of(context).button,
                    icon: Icons.settings_outlined,
                    onPressed: _store.openDiscoverySettings,
                  ),
              ],
            );
          },
        ),
      ),
    );
  }

  Widget _mixer(_Row row, _Aim? aim, bool busy) {
    final name = row.name != row.addr
        ? row.name
        : row.model.isNotEmpty
        ? ModelNames.of(row.model)
        : row.mixerType != MixerType.automatic
        ? row.mixerType.label
        : row.addr;
    if (aim?.row == row.key) {
      final failed = aim!.progress == null;
      return ConnectionRow(
        key: ValueKey(row.key),
        name: name,
        detail: failed ? 'Not connected' : 'Connecting…',
        progress: aim.progress,
        action: failed ? 'Try again' : 'Cancel',
        primary: failed,
        onAction: failed
            ? _retryConnection
            : _entering
            ? null
            : widget.openingServer != null
            ? widget.onCancelServer
            : _cancelConnection,
      );
    }
    final place = row.mixerType == MixerType.server
        ? Uri.tryParse(row.addr)?.authority ?? row.addr
        : row.addr;
    return ConnectionRow(
      key: ValueKey(row.key),
      name: name,
      detail: place == name ? '' : place,
      primary: row.connected || row.reachable,
      action: row.opensBrowser
          ? 'Browser'
          : row.connected
          ? 'Open mixer'
          : 'Connect',
      onAction: busy || row.unavailableReason != null
          ? null
          : () => _connectRow(row),
      unavailableReason: row.unavailableReason,
    );
  }

  void _discover() {
    _asked = true;
    _store.scan();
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
    // One that did not answer is there to be corrected.
    final failed = _store.connectError == null ? null : _store.lastProbe;
    final typed =
        failed != null &&
        !_rows().any(
          (row) =>
              _store.canonicalHost(row.addr) == _store.canonicalHost(failed),
        );
    showConsoleDialog<void>(
      context,
      builder: (context) => AddMixerDialog(
        address: typed ? failed : '',
        name: typed && _store.targetName != failed ? _store.targetName : '',
        mixerType: typed ? _store.lastMixerType : MixerType.automatic,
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

/// The brand with one box under it, in the same place for each page.
class StartFrame extends StatelessWidget {
  final List<Widget> children;

  /// In the middle of the lower edge.
  final Widget? footer;

  /// At the upper right.
  final Widget? corner;

  /// Height of the brand with a usual box, to center both.
  static const _content = 400.0;
  static const _wideContent = 460.0;

  const StartFrame({
    super.key,
    required this.children,
    this.footer,
    this.corner,
  });

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final sizes = ConnectionSizes.of(context);
    final wide = sizes == ConnectionSizes.wide;
    final box = Center(
      heightFactor: 1,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: sizes.width),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: AppDesign.spaceLg,
          children: children,
        ),
      ),
    );
    Widget scroll(EdgeInsets padding, Widget child) => ConsoleMoreBelow(
      surface: ConsolePalette.of(context).background,
      child: SizedBox.expand(
        child: SingleChildScrollView(padding: padding, child: child),
      ),
    );
    // A phone on its side has no height for the brand over the box.
    final body = AppDesign.landscapePhone(size)
        ? Row(
            children: [
              Expanded(
                child: Column(
                  children: [
                    const Expanded(child: Center(child: _Brand())),
                    if (footer case final footer?)
                      Padding(
                        padding: const EdgeInsets.only(
                          bottom: AppDesign.spaceLg,
                        ),
                        child: footer,
                      ),
                  ],
                ),
              ),
              Expanded(
                child: LayoutBuilder(
                  builder: (context, area) => scroll(
                    const EdgeInsets.fromLTRB(
                      0,
                      AppDesign.touchTarget + AppDesign.spaceLg,
                      AppDesign.spaceXl,
                      AppDesign.spaceLg,
                    ),
                    box,
                  ),
                ),
              ),
            ],
          )
        : Column(
            children: [
              Expanded(
                child: LayoutBuilder(
                  builder: (context, area) => scroll(
                    EdgeInsets.fromLTRB(
                      wide ? AppDesign.space2xl : AppDesign.spaceXl,
                      // The place of the brand depends on the window alone,
                      // not on how much is under it.
                      math.max(
                        AppDesign.touchTarget + AppDesign.space2xl,
                        (area.maxHeight - (wide ? _wideContent : _content)) / 2,
                      ),
                      wide ? AppDesign.space2xl : AppDesign.spaceXl,
                      AppDesign.spaceXl,
                    ),
                    Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        const _Brand(),
                        SizedBox(height: sizes.below),
                        box,
                      ],
                    ),
                  ),
                ),
              ),
              if (footer case final footer?)
                Padding(
                  padding: const EdgeInsets.symmetric(
                    vertical: AppDesign.spaceXl,
                  ),
                  child: footer,
                ),
            ],
          );
    return Stack(
      children: [
        body,
        if (corner case final corner?)
          Positioned(
            top: wide ? AppDesign.space2xl : AppDesign.spaceLg,
            right: wide ? AppDesign.space2xl : AppDesign.spaceLg,
            child: corner,
          ),
      ],
    );
  }
}

class _Brand extends StatelessWidget {
  const _Brand();

  @override
  Widget build(BuildContext context) {
    final sizes = ConnectionSizes.of(context);
    return FittedBox(
      fit: BoxFit.scaleDown,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        spacing: sizes.brandGap,
        children: [
          BrandLogo(size: sizes.logo, semanticsLabel: 'OpenFader logo'),
          Text(
            'OpenFader',
            style: AppDesign.type(
              sizes.brand,
              weight: FontWeight.w600,
              color: ConsolePalette.of(context).text,
            ),
          ),
        ],
      ),
    );
  }
}

/// Everything that is not about a mixer, in one menu.
class _MoreKey extends StatelessWidget {
  final VoidCallback onSettings, onHelp;
  final VoidCallback? onAddDevice, onOpenFile;
  final ValueChanged<BuildContext>? onPrepare;
  final MixDraftStore? drafts;
  const _MoreKey({
    required this.onSettings,
    required this.onHelp,
    required this.onAddDevice,
    required this.onOpenFile,
    required this.onPrepare,
    required this.drafts,
  });

  @override
  Widget build(BuildContext context) => switch (drafts) {
    final drafts? => ValueListenableBuilder(
      valueListenable: drafts.mixDraft,
      builder: (context, state, _) => _key(
        !state.busy && (state.draft != null || state.storageError != null),
      ),
    ),
    null => _key(false),
  };

  Widget _key(bool hasDraft) => ConsoleMoreKey(
    actions: [
      ConsoleMoreAction(
        'Settings',
        Icons.settings_outlined,
        (_) => onSettings(),
      ),
      if (onAddDevice case final add?)
        ConsoleMoreAction('Add device', Icons.qr_code_2, (_) => add()),
      if (onPrepare case final prepare?)
        ConsoleMoreAction(
          'Prepare a show',
          Icons.edit_calendar_outlined,
          prepare,
        ),
      if (hasDraft)
        ConsoleMoreAction(
          'Open draft',
          Icons.edit_note_outlined,
          (context) => showMixDraft(context, drafts!),
        ),
      if (onOpenFile case final open?)
        ConsoleMoreAction(
          'Open file',
          Icons.folder_open_outlined,
          (_) => open(),
        ),
      ConsoleMoreAction('Help', Icons.help_outline, (_) => onHelp()),
    ],
  );
}
