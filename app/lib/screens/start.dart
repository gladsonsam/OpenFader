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
import '../mixer/components/bar_status.dart' show BarProgressLine;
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

  /// Make a show for a mixer that is not here. Gets the key that asks.
  final ValueChanged<BuildContext>? onPrepare;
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
    this.onPrepare,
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
                size: _Sizes.of(context).button,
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
                _Box(
                  title: rows.any((row) => row.discovered)
                      ? 'Connections'
                      : 'Recent connections',
                  empty: _store.scanning
                      ? 'Scanning for mixers…'
                      : _store.lastScan == 'never'
                      ? 'No recent mixers'
                      : 'No mixers found',
                  rows: [for (final row in rows) _mixer(row, aim, busy)],
                  onRefresh: busy || _store.scanning
                      ? null
                      : failed
                      ? _retryConnection
                      : _discover,
                  onDiscover: busy || _store.scanning ? null : _discover,
                  onAdd: busy ? null : _showManualAdd,
                ),
                if (_store.discoveryPermissionHint != null)
                  ConsoleButton(
                    label: 'Allow network access',
                    size: _Sizes.of(context).button,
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
        ? row.model
        : row.mixerType != MixerType.automatic
        ? row.mixerType.label
        : row.addr;
    if (aim?.row == row.key) {
      final failed = aim!.progress == null;
      return _DeviceRow(
        key: ValueKey(row.key),
        name: name,
        detail: failed ? 'Not connected' : 'Connecting…',
        progress: aim.progress,
        action: failed ? 'Try again' : 'Cancel',
        primary: failed,
        onAction: failed
            ? _retryConnection
            : _entering || widget.openingServer != null
            ? null
            : _cancelConnection,
      );
    }
    final place = row.mixerType == MixerType.server
        ? Uri.tryParse(row.addr)?.authority ?? row.addr
        : row.addr;
    return _DeviceRow(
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
      builder: (context) => _ManualAddDialog(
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

/// The numbers of the page, for a phone and for a large window.
enum _Sizes {
  usual(
    logo: 50,
    brand: 34,
    brandGap: 16,
    below: 36,
    title: 21,
    detail: 17,
    side: 20,
    row: 20,
    width: 560,
    button: ConsoleButtonSize.large,
  ),
  wide(
    logo: 76,
    brand: 48,
    brandGap: 24,
    below: 56,
    title: 27,
    detail: 23,
    side: 28,
    row: 24,
    width: 680,
    button: ConsoleButtonSize.hero,
  );

  final double logo, brand, brandGap, below, title, detail, side, row, width;
  final ConsoleButtonSize button;
  const _Sizes({
    required this.logo,
    required this.brand,
    required this.brandGap,
    required this.below,
    required this.title,
    required this.detail,
    required this.side,
    required this.row,
    required this.width,
    required this.button,
  });

  static _Sizes of(BuildContext context) =>
      MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint
      ? wide
      : usual;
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
    final sizes = _Sizes.of(context);
    final wide = sizes == _Sizes.wide;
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
    final sizes = _Sizes.of(context);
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

  Future<void> _open(BuildContext anchor) async {
    final draft = drafts?.mixDraft.value;
    final hasDraft =
        draft != null &&
        !draft.busy &&
        (draft.draft != null || draft.storageError != null);
    PopupMenuItem<VoidCallback> item(
      String label,
      IconData icon,
      VoidCallback action,
    ) => PopupMenuItem(
      value: action,
      child: Row(
        spacing: AppDesign.spaceMd,
        children: [
          Icon(
            icon,
            size: AppDesign.iconSize,
            color: ConsolePalette.of(anchor).mutedText,
          ),
          Text(label),
        ],
      ),
    );
    final chosen = await showAnchoredMenu<VoidCallback>(anchor, [
      item('Settings', Icons.settings_outlined, onSettings),
      if (onAddDevice case final add?)
        item('Add device', Icons.qr_code_2, add),
      if (onPrepare case final prepare?)
        item(
          'Prepare a show',
          Icons.edit_calendar_outlined,
          () => prepare(anchor),
        ),
      if (hasDraft)
        item(
          'Open draft',
          Icons.edit_note_outlined,
          () => showMixDraft(anchor, drafts!),
        ),
      if (onOpenFile case final open?)
        item('Open file', Icons.folder_open_outlined, open),
      item('Help', Icons.help_outline, onHelp),
    ]);
    if (anchor.mounted) chosen?.call();
  }

  @override
  Widget build(BuildContext context) => Builder(
    builder: (anchor) => ConsoleIconButton(
      label: 'More',
      onPressed: () => unawaited(_open(anchor)),
      child: Icon(
        Icons.more_vert,
        size: AppDesign.spaceXl + AppDesign.spaceXs,
        color: ConsolePalette.of(context).mutedText,
      ),
    ),
  );
}

/// The mixers that are known or answer, and the two ways to get one.
class _Box extends StatelessWidget {
  final String title;

  /// In the place of the first mixer.
  final String empty;
  final List<Widget> rows;
  final VoidCallback? onRefresh, onDiscover, onAdd;
  const _Box({
    required this.title,
    required this.empty,
    required this.rows,
    required this.onRefresh,
    required this.onDiscover,
    required this.onAdd,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final sizes = _Sizes.of(context);
    final line = Divider(color: p.line, height: 1);
    return Container(
      decoration: BoxDecoration(
        color: p.chip,
        border: Border.all(color: p.lineCtl),
        borderRadius: BorderRadius.circular(AppDesign.panelRadius),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: EdgeInsets.fromLTRB(
              sizes.side,
              AppDesign.spaceMd,
              sizes.side - AppDesign.spaceSm,
              AppDesign.spaceMd,
            ),
            child: Row(
              children: [
                Expanded(
                  child: Semantics(
                    header: true,
                    child: Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: AppDesign.type(
                        sizes.title,
                        weight: FontWeight.w500,
                        color: p.text,
                      ),
                    ),
                  ),
                ),
                ConsoleIconButton(
                  label: 'Refresh',
                  onPressed: onRefresh,
                  child: const Icon(Icons.refresh),
                ),
              ],
            ),
          ),
          line,
          if (rows.isEmpty)
            Padding(
              padding: EdgeInsets.all(sizes.side),
              child: Semantics(
                liveRegion: true,
                child: Text(
                  empty,
                  style: AppDesign.type(sizes.detail, color: p.mutedText),
                ),
              ),
            ),
          for (final (index, row) in rows.indexed) ...[
            if (index > 0) line,
            row,
          ],
          line,
          Padding(
            padding: EdgeInsets.symmetric(
              horizontal: sizes.side - AppDesign.spaceXs,
              vertical: AppDesign.spaceMd,
            ),
            child: Row(
              spacing: AppDesign.spaceMd,
              children: [
                for (final (label, icon, action) in [
                  ('Discover', DesignSymbol.discover, onDiscover),
                  ('Add manually', DesignSymbol.add, onAdd),
                ])
                  Expanded(
                    child: ConsoleButton(
                      label: label,
                      size: sizes.button,
                      padding: ConsoleButtonPadding.tight,
                      leading: DesignIcon(icon, size: AppDesign.spaceXl),
                      onPressed: action,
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
  final String name, detail, action;
  final bool primary;
  final VoidCallback? onAction;
  final String? unavailableReason;

  /// How far it is while it is being connected.
  final ValueListenable<double>? progress;
  const _DeviceRow({
    super.key,
    required this.name,
    required this.detail,
    required this.action,
    required this.primary,
    required this.onAction,
    this.unavailableReason,
    this.progress,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final sizes = _Sizes.of(context);
    return Stack(
      children: [
        Padding(
          padding: EdgeInsets.symmetric(
            horizontal: sizes.side,
            vertical: sizes.row,
          ),
          child: Row(
            spacing: AppDesign.spaceMd,
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  spacing: AppDesign.spaceSm,
                  children: [
                    Text(
                      name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: AppDesign.type(
                        sizes.title,
                        weight: FontWeight.w500,
                        color: p.text,
                      ),
                    ),
                    if (detail.isNotEmpty)
                      Text(
                        detail,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: AppDesign.type(sizes.detail, color: p.mutedText),
                      ),
                  ],
                ),
              ),
              Semantics(
                hint: name,
                child: ConsoleReasonTap(
                  reason: onAction == null ? unavailableReason : null,
                  child: ConsoleButton(
                    label: action,
                    variant: primary
                        ? ConsoleButtonVariant.primary
                        : ConsoleButtonVariant.secondary,
                    size: sizes.button,
                    onPressed: onAction,
                  ),
                ),
              ),
            ],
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
    );
  }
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
  final String address, name;
  final MixerType mixerType;
  const _ManualAddDialog({
    required this.onSubmit,
    this.onConnectServer,
    this.address = '',
    this.name = '',
    this.mixerType = MixerType.automatic,
  });

  @override
  State<_ManualAddDialog> createState() => _ManualAddDialogState();
}

class _ManualAddDialogState extends State<_ManualAddDialog> {
  late final _addr = TextEditingController(text: widget.address);
  late final _name = TextEditingController(text: widget.name);
  late MixerType _mixerType = widget.mixerType;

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
    Widget field(String label, Widget control) => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceXs,
      children: [
        ConsoleText(
          label,
          role: ConsoleTextRole.controlLabel,
          tone: ConsoleTextTone.muted,
        ),
        control,
      ],
    );
    Widget text(
      String label,
      TextEditingController controller, {
      TextInputType? keyboard,
    }) => Semantics(
      label: label,
      child: TextField(
        controller: controller,
        keyboardType: keyboard,
        autocorrect: false,
        style: consoleTextStyle(context, ConsoleTextRole.controlLabel),
        onSubmitted: submit,
      ),
    );
    return ConsoleDialog(
      title: 'Add mixer manually',
      titleWidget: Row(
        children: [
          const Expanded(
            child: ConsoleText(
              'Add mixer manually',
              role: ConsoleTextRole.dialogTitle,
            ),
          ),
          ConsoleIconButton(
            label: 'Close',
            onPressed: () => Navigator.pop(context),
            child: const Icon(Icons.close),
          ),
        ],
      ),
      insetPadding: const EdgeInsets.all(AppDesign.spaceLg),
      content: SizedBox(
        width: AppDesign.dialogMaxWidth,
        child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: AppDesign.spaceLg,
        children: [
          field(
            'Type',
            ConsoleSelect<MixerType>(
              label: 'Type',
              expand: true,
              maxWidth: double.infinity,
              value: _mixerType,
              options: [
                for (final type in MixerType.values)
                  if (widget.onConnectServer != null ||
                      type != MixerType.server)
                    (type, type.label),
              ],
              onChanged: (type) => setState(() => _mixerType = type),
            ),
          ),
          field('Address', text('Address', _addr, keyboard: TextInputType.url)),
          if (_mixerType != MixerType.server)
            field('Name (optional)', text('Name', _name)),
          ConsoleButton(
            label: 'Connect',
            variant: ConsoleButtonVariant.primary,
            size: ConsoleButtonSize.large,
            onPressed: _submit,
          ),
        ],
      ),
      ),
    );
  }
}
