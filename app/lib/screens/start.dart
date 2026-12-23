// Connections start screen: the app front door with a compact recent-mixers box.
// Rows come from recents plus live engine devices. Entering the mixer happens
// only through an explicit user action or a user-initiated connect success.
library;

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart'
    show TargetPlatform, ValueListenable, defaultTargetPlatform, kIsWeb;
import 'package:flutter/services.dart' show Clipboard;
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
    // The list says why a connection failed.
    if (_store.connectError != null) {
      _pending = null;
      _pendingName = null;
    }
    if (_store.probing || _store.connectError != null) _lastError = err;
    if (err != null && err.isNotEmpty && err != _lastError) {
      _lastError = err;
      // An empty list says it in its own place.
      if (_rows().any((row) => row.discovered)) _showFeedback(err);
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

  /// It was in the list of those that were found.
  bool _enteredFound = false;

  Future<void> _persistAndEnter(
    String name,
    String addr,
    MixerType mixerType,
  ) async {
    final host = _store.canonicalHost(addr);
    setState(() {
      _entered = addr;
      _enteredFound = _rows().any(
        (row) => row.discovered && _store.canonicalHost(row.addr) == host,
      );
    });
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
            final message = _entering || server != null
                ? 'Opening the mixer'
                : _store.connectError ??
                      (_store.progressHint.isNotEmpty
                          ? _store.progressHint
                          : _store.progressStep);
            // A found mixer is saved as it opens. It stays where it is.
            bool isFound(_Row row) =>
                _entering && aimed(row) ? _enteredFound : row.discovered;
            final own = [
              for (final row in rows)
                if (!isFound(row)) row,
            ];
            final found = [
              for (final row in rows)
                if (isFound(row)) row,
            ];
            // With one mixer there is one thing to do.
            final single = rows.length == 1;
            String about(List<_Row> rows) =>
                rows.any((row) => row.key == aim?.row) ? message : '';
            List<Widget> list(List<_Row> rows) => [
              for (final row in rows) _mixer(row, aim, busy, one: single),
            ];
            return StartFrame(
              corner: [
                ConsoleButton(
                  label: 'Help',
                  leading: const DesignIcon(DesignSymbol.help),
                  variant: ConsoleButtonVariant.quiet,
                  onPressed: widget.onHelp,
                ),
                ConsoleButton(
                  label: 'Settings',
                  leading: const DesignIcon(DesignSymbol.settings),
                  variant: ConsoleButtonVariant.quiet,
                  onPressed: widget.onSettings,
                ),
              ],
              side: [
                ConsoleGroup(
                  title: 'Connect by address',
                  note: 'For a mixer that is not found',
                  end: ConsoleKey(
                    label: 'Add mixer',
                    icon: Icons.add,
                    horizontalPadding: AppDesign.spaceSm,
                    onPressed: busy ? null : _showManualAdd,
                    unavailableReason: 'Connecting…',
                  ),
                ),
                _WithoutMixer(
                  onOffline: _store.isOffline && !_store.showOpen && !busy
                      ? widget.onEnterMixer
                      : widget.onWorkOffline,
                  onOpenFile: widget.onOpenSceneFile,
                  onPrepare: busy ? null : widget.onPrepare,
                  prepares: widget.onPrepare != null,
                  drafts: widget.drafts,
                ),
                if (widget.onAddDevice case final add?)
                  OtherDevices(onAdd: add),
              ],
              children: [
                if (own.isNotEmpty)
                  MixerList(
                    title: 'Your mixers',
                    rows: list(own),
                    message: about(own),
                  ),
                MixerList(
                  title: 'Mixers found',
                  empty: noMixers(_store, others: own.isNotEmpty),
                  end: MixerSearchKey(
                    searching: _store.scanning,
                    onSearch: _store.scan,
                    primary:
                        rows.isEmpty && _store.discoveryPermissionHint == null,
                  ),
                  rows: list(found),
                  message: about(found),
                ),
                if (_store.discoveryPermissionHint case final hint?)
                  DiscoveryPermission(
                    hint: hint,
                    onOpen: _store.openDiscoverySettings,
                  ),
                // On a phone or a tablet that has no mixer of its own yet.
                if (_carried && own.isEmpty)
                  _JoinComputer(onPaste: busy ? null : _pasteLink),
              ],
            );
          },
        ),
      ),
    );
  }

  Widget _mixer(_Row row, _Aim? aim, bool busy, {required bool one}) {
    final name = row.name != row.addr
        ? row.name
        : row.model.isNotEmpty
        ? row.model
        : row.mixerType != MixerType.automatic
        ? row.mixerType.label
        : row.addr;
    final place = row.mixerType == MixerType.server
        ? Uri.tryParse(row.addr)?.authority ?? row.addr
        : row.addr;
    final detail = [
      if (row.model.isNotEmpty && row.model != name) row.model,
      if (place != name) place,
    ].join(', ');
    if (aim?.row == row.key) {
      final failed = aim!.progress == null;
      return MixerRow(
        key: ValueKey(row.key),
        name: name,
        detail: failed ? 'Not connected' : 'Connecting',
        reachable: !failed && row.reachable,
        progress: aim.progress,
        action: failed ? 'Try again' : 'Cancel',
        primary: failed,
        onAction: failed
            ? _retryConnection
            : _entering || widget.openingServer != null
            ? null
            : _cancelConnection,
        unavailableReason: 'Opening the mixer.',
      );
    }
    return MixerRow(
      key: ValueKey(row.key),
      name: name,
      detail: detail,
      current: row.connected,
      reachable: row.connected || row.reachable,
      primary: one,
      action: row.opensBrowser
          ? 'Browser'
          : row.connected
          ? 'Open mixer'
          : 'Connect',
      onAction: busy || row.unavailableReason != null
          ? null
          : () => _connectRow(row),
      unavailableReason: row.unavailableReason ?? 'Connecting…',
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

  /// Joins with a link that was copied. What happens next is asked first.
  Future<void> _pasteLink() async {
    String? text;
    try {
      text = (await Clipboard.getData(Clipboard.kTextPlain))?.text?.trim();
    } catch (_) {
      // Nothing that can be read.
    }
    if (!mounted) return;
    if (text != null && JoinLink.matches(text)) {
      openedJoinLink.value = text;
    } else {
      showConsoleNotice(
        context,
        const ConsoleNotice('No join link copied', icon: Icons.link_off),
      );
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

/// The brand with surfaces under it, in the same place for each page.
class StartFrame extends StatelessWidget {
  final List<Widget> children;

  /// More surfaces, beside [children] where there is room and under them
  /// elsewhere.
  final List<Widget> side;

  /// Keys at the upper right.
  final List<Widget> corner;

  /// Height of the brand with the usual surfaces, to center both.
  static const _content = 580.0;
  static const _wideContent = 460.0;

  const StartFrame({
    super.key,
    required this.children,
    this.side = const [],
    this.corner = const [],
  });

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final wide = size.width > AppDesign.settingsSidebarBreakpoint;
    // A phone on its side has no height for the brand over the surfaces.
    final short = AppDesign.landscapePhone(size);
    final beside =
        side.isNotEmpty &&
        (size.width >= AppDesign.twoColumnBreakpoint || short);
    Widget column(List<Widget> children) => Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: AppDesign.spaceMd,
      children: children,
    );
    final surfaces = Center(
      heightFactor: 1,
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxWidth: beside
              ? AppDesign.dialogMaxWidth * 2
              : AppDesign.dialogMaxWidth,
        ),
        child: beside
            ? Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: AppDesign.spaceMd,
                children: [
                  Expanded(child: column(children)),
                  Expanded(child: column(side)),
                ],
              )
            : column([...children, ...side]),
      ),
    );
    Widget scroll(EdgeInsets padding, Widget child) => ConsoleMoreBelow(
      surface: ConsolePalette.of(context).background,
      child: SizedBox.expand(
        child: SingleChildScrollView(padding: padding, child: child),
      ),
    );
    if (short) {
      return Column(
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
            child: Row(
              spacing: AppDesign.spaceXs,
              children: [
                const _Brand(size: _BrandSize.line),
                const Spacer(),
                ...corner,
              ],
            ),
          ),
          Expanded(
            child: scroll(
              const EdgeInsets.fromLTRB(
                AppDesign.spaceMd,
                AppDesign.spaceXs,
                AppDesign.spaceMd,
                AppDesign.spaceMd,
              ),
              surfaces,
            ),
          ),
        ],
      );
    }
    return LayoutBuilder(
      builder: (context, box) {
        // The place of the brand depends on the window alone, not on how much
        // is under it.
        final room = box.maxHeight - (wide ? _wideContent : _content);
        final top = wide ? AppDesign.spaceXl : AppDesign.spaceLg;
        return Stack(
          children: [
            scroll(
              EdgeInsets.fromLTRB(
                wide ? AppDesign.space2xl : AppDesign.spaceMd,
                math.max(
                  top + AppDesign.controlHeight + AppDesign.spaceSm,
                  room / 2,
                ),
                wide ? AppDesign.space2xl : AppDesign.spaceMd,
                AppDesign.spaceXl,
              ),
              Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  _Brand(size: wide ? _BrandSize.wide : _BrandSize.usual),
                  SizedBox(
                    height: wide ? AppDesign.space2xl : AppDesign.spaceXl,
                  ),
                  surfaces,
                ],
              ),
            ),
            if (corner.isNotEmpty)
              Positioned(
                top: 0,
                left: 0,
                right: 0,
                // The page goes under it.
                child: ColoredBox(
                  color: ConsolePalette.of(context).background,
                  child: Padding(
                    padding: EdgeInsets.fromLTRB(
                      AppDesign.spaceMd,
                      top,
                      wide ? AppDesign.spaceXl : AppDesign.spaceMd,
                      AppDesign.spaceXs,
                    ),
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.end,
                      spacing: AppDesign.spaceXs,
                      children: corner,
                    ),
                  ),
                ),
              ),
          ],
        );
      },
    );
  }
}

enum _BrandSize {
  /// In one line with the keys.
  line(AppDesign.space2xl, AppDesign.sectionTitle, AppDesign.spaceSm),
  usual(50, 34, AppDesign.spaceLg),
  wide(76, 48, AppDesign.spaceXl);

  final double logo, text, gap;
  const _BrandSize(this.logo, this.text, this.gap);
}

class _Brand extends StatelessWidget {
  final _BrandSize size;
  const _Brand({required this.size});

  @override
  Widget build(BuildContext context) => FittedBox(
    fit: BoxFit.scaleDown,
    child: Row(
      mainAxisSize: MainAxisSize.min,
      spacing: size.gap,
      children: [
        BrandLogo(size: size.logo, semanticsLabel: 'OpenFader logo'),
        Text(
          'OpenFader',
          style: AppDesign.type(
            size.text,
            weight: FontWeight.w600,
            color: ConsolePalette.of(context).text,
          ),
        ),
      ],
    ),
  );
}

/// A phone or a tablet, which has a camera for the code of a computer.
bool get _carried =>
    !kIsWeb &&
    (defaultTargetPlatform == TargetPlatform.android ||
        defaultTargetPlatform == TargetPlatform.iOS);

/// How this device joins a computer that runs the mixer.
class _JoinComputer extends StatelessWidget {
  final VoidCallback? onPaste;
  const _JoinComputer({required this.onPaste});

  static const _picture = Size(AppDesign.touchTarget * 1.25, 40);

  @override
  Widget build(BuildContext context) => ConsoleSections(
    clip: false,
    children: [
      Padding(
        padding: AppDesign.panelPadding.copyWith(top: AppDesign.spaceXs),
        child: LayoutBuilder(
          builder: (context, box) => Row(
            spacing: AppDesign.spaceMd,
            children: [
              // Large text needs the room for its words.
              if (box.maxWidth >= AppDesign.touchTarget * 6.75)
                ExcludeSemantics(
                  child: CustomPaint(
                    size: _picture,
                    painter: _JoinPainter(ConsolePalette.of(context)),
                  ),
                ),
              Expanded(
                child: ConsoleGroupTitle(
                  'Join a computer',
                  note: 'Scan its code with the camera',
                  end: ConsoleKey(
                    label: 'Paste link',
                    semanticLabel: 'Join with the copied link',
                    horizontalPadding: AppDesign.spaceSm,
                    onPressed: onPaste,
                    unavailableReason: 'Connecting…',
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    ],
  );
}

/// A computer with a code on its screen, and a phone in front of it.
class _JoinPainter extends CustomPainter {
  final ConsolePalette palette;
  const _JoinPainter(this.palette);

  @override
  void paint(Canvas canvas, Size size) {
    // Drawn on 55 by 40.
    canvas.scale(size.width / 55, size.height / 40);
    final line = Paint()
      ..color = palette.mutedText
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.5
      ..strokeCap = StrokeCap.round;
    final fill = Paint()..color = palette.text;
    RRect round(double x, double y, double w, double h, double r) =>
        RRect.fromRectAndRadius(Rect.fromLTWH(x, y, w, h), Radius.circular(r));
    canvas
      ..drawRRect(round(2, 3, 40, 27, 3), line)
      ..drawLine(const Offset(1, 35), const Offset(32, 35), line);
    // The corners of a code, and a few of its dots.
    for (final (x, y) in const [(9.0, 7.0), (21.0, 7.0), (9.0, 19.0)]) {
      canvas
        ..drawRect(
          Rect.fromLTWH(x + .75, y + .75, 5.5, 5.5),
          Paint()
            ..color = palette.text
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.5,
        )
        ..drawRect(Rect.fromLTWH(x + 2.5, y + 2.5, 2, 2), fill);
    }
    for (final (x, y) in const [
      (18.0, 9.0),
      (18.0, 15.0),
      (12.0, 16.0),
      (21.0, 17.0),
      (24.0, 20.0),
      (18.0, 23.0),
      (21.0, 23.0),
    ]) {
      canvas.drawRect(Rect.fromLTWH(x, y, 2, 2), fill);
    }
    final phone = round(35, 9, 17, 29, 3);
    canvas
      ..drawRRect(phone, Paint()..color = palette.well)
      ..drawRRect(phone, line..color = palette.text);
    // What its camera looks for.
    final frame = Path();
    for (final (x, y, dx, dy) in const [
      (39.0, 18.0, 3.0, 3.0),
      (48.0, 18.0, -3.0, 3.0),
      (39.0, 28.0, 3.0, -3.0),
      (48.0, 28.0, -3.0, -3.0),
    ]) {
      frame
        ..moveTo(x + dx, y)
        ..lineTo(x, y)
        ..lineTo(x, y + dy);
    }
    canvas.drawPath(frame, line..color = palette.accent);
  }

  @override
  bool shouldRepaint(_JoinPainter old) => old.palette != palette;
}

/// What can be done while no mixer is there.
class _WithoutMixer extends StatelessWidget {
  final VoidCallback onOffline;
  final VoidCallback? onOpenFile;
  final ValueChanged<BuildContext>? onPrepare;

  /// Shows can be made here, also while [onPrepare] waits.
  final bool prepares;
  final MixDraftStore? drafts;
  const _WithoutMixer({
    required this.onOffline,
    required this.onOpenFile,
    required this.onPrepare,
    required this.prepares,
    required this.drafts,
  });

  @override
  Widget build(BuildContext context) => switch (drafts) {
    final drafts? => ValueListenableBuilder(
      valueListenable: drafts.mixDraft,
      builder: (context, state, _) => _group(
        draft: state.draft == null && state.storageError == null
            ? null
            : ConsoleKey(
                label: 'Open draft',
                icon: Icons.edit_note_outlined,
                expand: true,
                onPressed: state.busy
                    ? null
                    : () => showMixDraft(context, drafts),
              ),
      ),
    ),
    null => _group(),
  };

  Widget _group({Widget? draft}) => ConsoleGroup(
    title: 'Without a mixer',
    note: prepares
        ? 'A prepared show is saved and can be put on your mixer later.'
        : null,
    children: [
      ConsoleKeys(
        children: [
          ConsoleKey(
            label: 'Work offline',
            icon: Icons.cloud_off_outlined,
            expand: true,
            horizontalPadding: AppDesign.spaceSm,
            onPressed: onOffline,
          ),
          if (prepares)
            Builder(
              builder: (anchor) => ConsoleKey(
                label: 'Prepare a show',
                icon: Icons.edit_calendar_outlined,
                expand: true,
                horizontalPadding: AppDesign.spaceSm,
                unavailableReason: 'Connecting…',
                onPressed: switch (onPrepare) {
                  final prepare? => () => prepare(anchor),
                  null => null,
                },
              ),
            ),
          if (onOpenFile case final open?)
            ConsoleKey(
              label: 'Open file',
              semanticLabel: 'Open scene or preset',
              icon: Icons.folder_open_outlined,
              expand: true,
              horizontalPadding: AppDesign.spaceSm,
              onPressed: open,
            ),
          ?draft,
        ],
      ),
    ],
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
                  hint: '192.168.1.20 or a join link',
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
            label: 'Connect',
            section: true,
            onPressed: _problem == null ? _submit : null,
            unavailableReason: _problem,
          ),
        ),
      ],
    );
  }
}
