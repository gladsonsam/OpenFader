// Settings: a few large rows that each open a page. Where there is room the rows
// stay at the left and the open page is at the right.
// All preferences and mixes use the real services.
// Screens stay constructor-injected so Area A can implement the store.
library;

import 'dart:async';

import '../core/app_updates.dart';
import '../core/app_version.dart';
import '../core/layout_file_store.dart';
import '../core/plain_error.dart';
import '../widgets/inline_feedback.dart';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show Clipboard, ClipboardData, rootBundle;
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../core/access_limits.dart';
import '../core/destination_controls.dart';
import '../core/join_host.dart';
import '../core/remote_access.dart';
import '../core/mixer_name.dart';
import '../core/name_action.dart';
import '../core/setup_action.dart';
import '../core/stored_lan.dart';
import '../widgets/destination_control_editor.dart';
import '../widgets/remote_client_access.dart';
import '../widgets/mixer_name.dart';
import '../widgets/setup_action_dialog.dart';
import '../widgets/stored_lan.dart';
import 'settings_access.dart';

import '../mixer/layout_setups.dart';
import '../mixer/start_layout.dart';
import '../core/prepared_show.dart';
import '../settings/backup.dart';
import '../settings/mixes.dart';
import '../settings/prefs.dart';
import '../settings/recents.dart';
import '../ui/console.dart';
import '../desktop/desktop_integration.dart';

part 'settings/navigation.dart';
part 'settings/sharing.dart';
part 'settings/search.dart';
part 'settings/section_widgets.dart';
part 'settings/controls.dart';
part 'settings/mixer_setup.dart';
part 'settings/layouts.dart';
part 'settings/files.dart';
part 'settings/appearance.dart';
part 'settings/colors.dart';
part 'settings/help.dart';
part 'settings/licences.dart';

/// The pages. One with a [parent] opens from a key of that page.
enum SettingsSection {
  connections('Connections', Icons.router_outlined),
  sharing('Sharing', Icons.devices),
  mixer('This mixer', Icons.tune),
  access('Access limits', Icons.lock_outline, mixer),
  layout('Mixer page', Icons.dashboard_customize_outlined),
  look('Look and controls', Icons.palette_outlined),
  files('Files', Icons.folder_outlined),
  help('Help', Icons.help_outline),
  connectionHelp('Connection help', Icons.wifi_find, help),
  keyboard('Keyboard', Icons.keyboard_outlined, help);

  const SettingsSection(this.label, this.icon, [this.parent]);
  final String label;
  final IconData icon;
  final SettingsSection? parent;
  SettingsSection get top => parent ?? this;
}

/// A page or an action elsewhere in the app that Settings leads to.
class SettingsLink {
  final String label;
  final IconData icon;

  /// Other names that search knows it by.
  final String words;

  /// Where it is in the app, under its name in the results.
  final String? place;

  /// Where its row is, or that only search knows it.
  final SettingsLinkPlace row;
  final VoidCallback onOpen;
  const SettingsLink(
    this.label,
    this.icon, {
    this.words = '',
    this.place,
    this.row = SettingsLinkPlace.search,
    required this.onOpen,
  });
}

enum SettingsLinkPlace {
  /// Under the pages, before Help.
  last,

  /// On the page of the mixer.
  mixer,

  /// On the help page.
  help,

  /// In the menu of the three dots.
  more,
  search,
}

typedef _SettingsConfirm = Future<void> Function({
  required String title,
  required String body,
  required String action,
  required Future<void> Function() onConfirm,
});

/// The setup of a mixer as it was last read, for while it is away.
class KeptMixerSetup {
  final String name, model;
  final bool renames, lan;
  final List<DestinationControlVm> controls;
  final List<SetupAction> actions;
  const KeptMixerSetup({
    required this.name,
    required this.model,
    required this.renames,
    required this.lan,
    required this.controls,
    required this.actions,
  });
}

// Implemented by the shell over prefs, recents, mixes, and platform plugins.
abstract class SettingsStore extends ChangeNotifier {
  PrefsService get prefs;
  AccessLimitsStore get accessLimits;
  RecentMixers get recents;
  LocalMixStore get mixes;
  bool get mixerConnected;

  /// A real mixer is open, not the one to work offline with.
  bool get mixerChosen;

  /// What the open mixer is called here, or its model.
  String get openMixerName;

  /// Whether this device may set up the mixer that is open. Null while there
  /// is no mixer, or its host has not said it yet.
  bool? get mixerSetupOpen;
  String? get exclusiveSoloScope;

  /// Whether the open mixer tells the levels it needs.
  bool get liveHelpOffered;
  StoredLanStore get storedLan;
  SetupActionStore get setup;
  MixerNameStore get mixerName;
  List<DestinationControlVm> get mixerSetupControls;

  /// Null while a mixer is connected, or when none was.
  KeptMixerSetup? get keptMixerSetup;
  int get controlAccessEpoch;
  bool mixerSetupControlIsCurrent(DestinationControlVm control);
  Future<String?> setMixerSetupControl(
    DestinationControlVm control,
    double value,
  );

  LayoutFileStore get layouts;

  /// The size of the temporary files.
  Future<int> cacheBytes();

  Future<String?> importMix();
  Future<void> exportMix(LocalMix mix);
  Future<void> deleteMix(LocalMix mix);

  /// The parts that can go to a backup and come back from one now.
  Set<BackupPart> get backupParts;

  /// Why [part] of a backup cannot come back now.
  String? backupPartClosed(BackupPart part);

  /// Gives what could not go into it now.
  Future<List<String>> exportBackup();

  /// Null when nothing was chosen. Changes nothing.
  Future<BackupFile?> pickBackup();

  /// What the prepared shows of a backup meet here. Changes nothing.
  Future<PreparedMeeting> meetPrepared(BackupFile file);

  /// Adds [parts] beside what is here. Only the prepared shows in [replacing]
  /// take the place of another one.
  Future<void> addBackup(
    BackupFile file,
    Set<BackupPart> parts, {
    Set<PreparedCopy> replacing,
  });
  Future<void> clearCache();
  Future<void> forgetMixers();
  Future<void> resetPrefs();
  Future<void> deleteLayouts();
  Future<void> deleteMixes();
  Future<void> fullReset();
  Future<void> exportDiagnostics();

  /// Null where the app cannot get new versions by itself.
  AppUpdates? get updates;
}

/// Puts lines on a page, with what is rarely needed in its menu.
typedef SettingsFrame =
    Widget Function(List<ConsoleMoreAction> more, List<Widget> children);

class U4SettingsPage extends StatefulWidget {
  final DesktopIntegration? desktop;
  final SettingsStore store;
  /// Opens where this was left, and keeps it up to date.
  final SettingsPlace? place;
  final VoidCallback onClose;
  final bool embedded;
  final bool displayOnly;
  final VoidCallback onOpenMixer;

  /// Opens Edit on the mixer. Null while no mixer is open.
  final VoidCallback? onEditLayout;

  /// Pages and actions of the app that are not in Settings itself.
  final List<SettingsLink> links;

  /// The page of the connections, in the frame that it gets. Null before a
  /// mixer is chosen, where the start page has them.
  final Widget Function(SettingsFrame page)? connections;

  /// Who may connect to this computer. Null where it shares nothing, or its
  /// user may not choose.
  final JoinHostStore? sharing;

  /// Shows a code for another device to join with.
  final VoidCallback? onAddDevice;

  /// What went wrong with the server this app belongs to.
  final String serverError;

  const U4SettingsPage({
    super.key,
    this.place,
    this.desktop,
    required this.store,
    required this.onClose,
    required this.onOpenMixer,
    this.onEditLayout,
    this.links = const [],
    this.connections,
    this.sharing,
    this.onAddDevice,
    this.serverError = '',
    this.embedded = false,
    this.displayOnly = false,
  });

  @override
  State<U4SettingsPage> createState() => _U4SettingsPageState();
}


class _U4SettingsPageState extends State<U4SettingsPage> {
  /// The pages stand beside the open one. On a small phone on its side the bar
  /// of the app takes the room for that.
  bool get _hasSidebar {
    final size = MediaQuery.sizeOf(context);
    return size.width >= AppDesign.twoColumnBreakpoint ||
        !widget.embedded && AppDesign.landscapePhone(size);
  }

  late final _place = widget.place ?? SettingsPlace();

  /// The open page. Without a sidebar there may be none.
  SettingsSection get _sel => _place._section;
  SettingsSection? get _page => _place._page;

  final _query = TextEditingController();
  final _target = ValueNotifier<String?>(null);

  /// The layouts were in the list. They stay while the mixer is away, so that
  /// nothing moves under a finger. So does the setup of the mixer.
  bool _layoutSeen = false, _setupSeen = false, _mixerSeen = false;

  bool get _setupOpen => _setupSeen = widget.store.mixerSetupOpen ?? _setupSeen;

  bool _offered(SettingsSection section) => switch (section) {
    // On the start page nothing is open yet.
    SettingsSection.mixer || SettingsSection.access =>
      _mixerSeen =
          _mixerSeen ||
          widget.connections != null ||
          widget.store.mixerChosen,
    SettingsSection.connections => widget.connections != null,
    SettingsSection.sharing => widget.sharing != null,
    SettingsSection.layout =>
      _layoutSeen =
          _layoutSeen ||
          widget.onEditLayout != null ||
          widget.store.layouts.unavailable == null ||
          widget.store.layouts.hasPrevious,
    SettingsSection.keyboard => _KeyboardKeys.useful,
    _ => true,
  };

  List<_Found> get _found => [
    for (final found in _findSettings(
      _query.text,
      widget.store,
      widget.desktop != null,
      widget.links,
    ))
      if (found.link != null ||
          _offered(found.section) &&
              (found.row != 'Edit mixer' || widget.onEditLayout != null) &&
              (!found.ofMixer || _setupOpen))
        found,
  ];

  /// The pages, with the links of their kind among them.
  List<Widget> _rows({required bool wide}) {
    List<Widget> links(SettingsLinkPlace place) => [
      for (final link in widget.links)
        if (link.row == place)
          ConsoleLinkRow(
            icon: link.icon,
            label: link.label,
            selected: wide ? false : null,
            onPressed: (_) => link.onOpen(),
          ),
    ];
    Widget page(SettingsSection section) => ConsoleLinkRow(
      icon: section.icon,
      label: section.label,
      selected: wide ? section == _sel.top : null,
      onPressed: (_) => _select(section),
    );
    return [
      for (final section in SettingsSection.values)
        if (section.parent == null &&
            section != SettingsSection.help &&
            _offered(section))
          page(section),
      ...links(SettingsLinkPlace.last),
      page(SettingsSection.help),
    ];
  }

  /// The first row of the list: the search, and what is rarely needed.
  Widget get _searchRow => ConsolePageRow(
    more: [
      for (final link in widget.links)
        if (link.row == SettingsLinkPlace.more)
          ConsoleMoreAction(link.label, link.icon, (_) => link.onOpen()),
      if (widget.desktop case final desktop?)
        ConsoleMoreAction(
          'Quit OpenFader',
          Icons.power_settings_new,
          (anchor) => _runSettingsAction(anchor, desktop.requestQuit),
        ),
    ],
    child: _SettingsSearchField(query: _query, onOpen: _openFirst),
  );

  void _openFound(_Found found) {
    _query.clear();
    if (found.link case final link?) return link.onOpen();
    _target.value = found.row;
    _select(found.section);
    // A row that is not there now must not light up on a later visit.
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _target.value = null;
      }),
    );
  }

  void _openFirst() {
    if (_found.firstOrNull case final found?) _openFound(found);
  }

  Widget? get _results => _query.text.trim().isEmpty
      ? null
      : _SettingsResults(found: _found, onOpen: _openFound);

  void _select(SettingsSection? section) {
    FocusScope.of(context).unfocus();
    setState(() {
      _place._page = section;
      if (section != null) _place._section = section;
    });
  }

  void _back({required bool wide}) {
    final open = wide ? _sel : _page;
    if (_query.text.isNotEmpty) {
      _query.clear();
    } else if (widget.displayOnly) {
      open == null || open.parent == null
          ? widget.onClose()
          : _select(open.parent);
    } else if (open == null || wide && open.parent == null) {
      widget.onClose();
    } else {
      _select(open.parent);
    }
  }

  final _feedback = InlineFeedbackController();
  @override
  void dispose() {
    _feedback.dispose();
    _query.dispose();
    _target.dispose();
    super.dispose();
  }

  @override
  void initState() {
    super.initState();
    if (!_offered(_sel)) {
      if (_page == _sel) _place._page = null;
      _place._section = SettingsSection.values.firstWhere(
        (section) => section.parent == null && _offered(section),
      );
    }
    _query.addListener(() => setState(() {}));
  }

  void _showFeedback(String msg) {
    if (!mounted) return;
    _feedback.show(msg);
  }

  Future<void> _confirm({
    required String title,
    required String body,
    required String action,
    required Future<void> Function() onConfirm,
  }) async {
    final accessEpoch = widget.store.accessLimits.controlAccessEpoch;
    final ok = await showConsoleConfirmation(
      context,
      title: title,
      message: body,
      confirmLabel: action,
      danger: true,
    );
    if (ok == true) {
      try {
        if (widget.store.accessLimits.controlAccessEpoch != accessEpoch) {
          throw StateError('Your access changed. Open this again.');
        }
        await onConfirm();
        if (mounted) setState(() {});
      } catch (error) {
        _showFeedback(plainError(error));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final wide = _hasSidebar;
    return PageStorage(
      bucket: _place._scrolls,
      child: _SettingsTarget(notifier: _target, child: _scaffold(wide)),
    );
  }

  Widget _scaffold(bool wide) {
    return Scaffold(
      backgroundColor: ConsolePalette.of(context).page,
      // Dialogs handle their own keyboard insets; keep navigation at full height.
      resizeToAvoidBottomInset: false,
      body: SafeArea(
        child: InlineFeedbackScope(
          expand: true,
          controller: _feedback,
          builder: (context) => ListenableBuilder(
            listenable: widget.store,
            builder: (context, _) {
              final only = widget.displayOnly;
              final open = only ? _page ?? SettingsSection.look : _page;
              return PopScope(
                canPop: only && open!.parent == null,
                onPopInvokedWithResult: (didPop, result) {
                  if (!didPop) _back(wide: wide && !only);
                },
                child: wide && !only
                    ? _tablet()
                    : _paged(
                        open,
                        open == null ? _overviewList() : _subpage(open),
                      ),
              );
            },
          ),
        ),
      ),
    );
  }

  /// Each section has a scroll position of its own.
  Widget _paged(SettingsSection? section, Widget child) => SizedBox.expand(
    key: ValueKey(section),
    child: child,
  );

  /// The first row of a page. It does not scroll away.
  Widget _head(
    SettingsSection section,
    List<ConsoleMoreAction> more, {
    required bool wide,
  }) {
    final back = !wide || section.parent != null;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
      child: ConsolePageRow(
        more: more,
        child: Row(
          spacing: AppDesign.spaceXs,
          children: [
            if (back)
              ConsoleIconButton(
                label: section.parent?.label ?? 'Settings',
                onPressed: () => _back(wide: wide),
                child: const Icon(Icons.chevron_left),
              ),
            Expanded(
              child: Semantics(
                header: true,
                child: ConsoleText(
                  section.label,
                  role: ConsoleTextRole.dialogTitle,
                  weight: FontWeight.w500,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  /// Before a mixer is open there is no bar of the app over this page.
  Widget _topbar({
    required String title,
    required bool showBack,
    List<ConsoleMoreAction> more = const [],
  }) {
    if (widget.embedded) return const SizedBox.shrink();
    final wide = _hasSidebar;
    final sideways = AppDesign.landscapePhone(MediaQuery.sizeOf(context));
    final palette = ConsolePalette.of(context);
    return Container(
      height: sideways
          ? AppDesign.controlBarMinHeight
          : wide
          ? 104
          : 88,
      padding: sideways
          ? const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd)
          : wide
          ? const EdgeInsets.symmetric(horizontal: AppDesign.spaceXl)
          : const EdgeInsets.fromLTRB(
              AppDesign.spaceMd,
              AppDesign.spaceXl,
              AppDesign.spaceMd,
              AppDesign.spaceMd,
            ),
      decoration: BoxDecoration(
        color: palette.headerBg,
        border: Border(bottom: BorderSide(color: palette.line)),
      ),
      child: Row(
        children: [
          if (showBack) ...[
            _IconBtn(
              label: _page == null
                  ? 'Back to previous screen'
                  : 'Back to ${_page!.parent?.label ?? 'Settings'}',
              onTap: () => _back(wide: false),
              child: Icon(
                Icons.arrow_back,
                size: AppDesign.iconSize,
                color: palette.mutedText,
              ),
            ),
            const SizedBox(width: 14),
          ],
          Expanded(
            child: ConsoleShrink(
              child: Text(
                title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: AppDesign.text(
                  family: AppDesign.font,
                  size: wide && !sideways ? 34 : 22,
                  weight: FontWeight.w600,
                  color: palette.text,
                ),
              ),
            ),
          ),
          ConsoleMoreKey(actions: more),
          _IconBtn(
            label: 'Close Settings',
            onTap: widget.onClose,
            child: Icon(
              Icons.close,
              size: AppDesign.iconSize,
              color: palette.mutedText,
            ),
          ),
        ],
      ),
    );
  }

  Widget _tablet() {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _topbar(title: 'Settings', showBack: false),
        ConsoleFeedback(message: widget.serverError),
        Expanded(
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _Sidebar(
                rows: _rows(wide: true),
                search: _searchRow,
                results: _results,
              ),
              Expanded(child: _paged(_sel, _open(_sel, wide: true))),
            ],
          ),
        ),
      ],
    );
  }

  Widget _overviewList() {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _topbar(title: 'Settings', showBack: true),
        ConsoleFeedback(message: widget.serverError),
        Padding(
          padding: const EdgeInsets.fromLTRB(
            AppDesign.spaceMd,
            AppDesign.spaceXs,
            AppDesign.spaceMd,
            AppDesign.spaceSm,
          ),
          child: _searchRow,
        ),
        Expanded(
          child: _results != null
              ? Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: AppDesign.spaceMd,
                  ),
                  child: _results,
                )
              : SingleChildScrollView(
                  key: const PageStorageKey('settings-overview'),
                  padding: const EdgeInsets.fromLTRB(
                    AppDesign.spaceMd,
                    0,
                    AppDesign.spaceMd,
                    AppDesign.spaceXl,
                  ),
                  child: ConsoleSections(children: _rows(wide: false)),
                ),
        ),
      ],
    );
  }

  Widget _subpage(SettingsSection section) => _open(section, wide: false);

  /// One page: its first row, and what it is for.
  Widget _open(SettingsSection section, {required bool wide}) {
    if (widget.connections case final connections?
        when section == SettingsSection.connections) {
      return connections(
        (more, children) => _pageOf(section, children, more: more, wide: wide),
      );
    }
    if (section == SettingsSection.access) {
      return AccessLimitsDetail(
        store: widget.store.accessLimits,
        page: (more, children) =>
            _pageOf(section, children, more: more, wide: wide),
      );
    }
    return _pageOf(section, [_detail(section)], wide: wide);
  }

  /// Of a page to read.
  static const _textWidth =
      AppDesign.dialogMaxWidth + AppDesign.touchTarget * 4;

  Widget _pageOf(
    SettingsSection section,
    List<Widget> children, {
    List<ConsoleMoreAction> more = const [],
    required bool wide,
  }) {
    final only = widget.displayOnly && section.parent == null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (wide || widget.embedded)
          _head(section, more, wide: wide)
        else
          _topbar(
            title: only ? 'Settings' : section.label,
            // There is only one page, and it has a key to close it.
            showBack: !only,
            more: more,
          ),
        Expanded(
          child: SingleChildScrollView(
            key: PageStorageKey(section),
            padding: EdgeInsets.fromLTRB(
              AppDesign.spaceMd,
              wide || widget.embedded ? 0 : AppDesign.spaceMd,
              AppDesign.spaceMd,
              AppDesign.spaceXl,
            ),
            child: Align(
              alignment: Alignment.topLeft,
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  maxWidth: switch (section) {
                    SettingsSection.connectionHelp ||
                    SettingsSection.keyboard => _textWidth,
                    _ => double.infinity,
                  },
                ),
                child: _Column(children),
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _detail(SettingsSection section) => switch (section) {
    // It can go while the page is open, with the rights of the user.
    SettingsSection.sharing => switch (widget.sharing) {
      final sharing? => _SharingDetail(
        store: sharing,
        onAddDevice: widget.onAddDevice,
      ),
      null => const SizedBox.shrink(),
    },
    SettingsSection.mixer => _MixerDetail(
      store: widget.store,
      links: widget.links,
      setup: _setupOpen,
      onOpen: _select,
    ),
    // These build their own page.
    SettingsSection.connections ||
    SettingsSection.access => const SizedBox.shrink(),
    SettingsSection.layout => _LayoutDetail(
      store: widget.store,
      onEdit: widget.onEditLayout,
      toast: _showFeedback,
    ),
    SettingsSection.look => _LookDetail(
      store: widget.store,
      desktop: widget.desktop,
      ownMix: widget.displayOnly,
    ),
    SettingsSection.files => _FilesDetail(
      store: widget.store,
      toast: _showFeedback,
      confirm: _confirm,
      onOpenMixer: widget.onOpenMixer,
    ),
    SettingsSection.help => _HelpDetail(
      store: widget.store,
      links: widget.links,
      toast: _showFeedback,
      onOpen: _select,
    ),
    SettingsSection.connectionHelp => const _ConnectionHelp(),
    SettingsSection.keyboard => const _KeyboardKeys(),
  };
}
