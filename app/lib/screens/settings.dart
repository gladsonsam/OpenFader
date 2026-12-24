// Settings: tablet sidebar and detail split with a phone overview list and subpages.
// All preferences and mixes use the real services.
// Screens stay constructor-injected so Area A can implement the store.
library;

import 'dart:async';

import '../core/layout_file_store.dart';
import '../core/plain_error.dart';
import '../widgets/inline_feedback.dart';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:url_launcher/url_launcher.dart';

import '../core/access_limits.dart';
import '../core/destination_controls.dart';
import '../core/mixer_name.dart';
import '../core/name_action.dart';
import '../core/setup_action.dart';
import '../core/stored_lan.dart';
import '../widgets/destination_control_editor.dart';
import '../widgets/mixer_name.dart';
import '../widgets/setup_action_dialog.dart';
import '../widgets/stored_lan.dart';
import 'settings_access.dart';
import 'connection.dart' show MixerType;

import '../mixer/components/layout_pictures.dart' show PagePicture;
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
part 'settings/search.dart';
part 'settings/section_widgets.dart';
part 'settings/controls.dart';
part 'settings/connections.dart';
part 'settings/mixer_setup.dart';
part 'settings/mixes.dart';
part 'settings/data.dart';
part 'settings/appearance.dart';
part 'settings/colors.dart';
part 'settings/about.dart';

enum SettingsSection {
  connections('Startup & saved mixers', Icons.history),
  layout('Edit mixer', Icons.dashboard_customize_outlined),
  mixer('Mixer setup', Icons.tune),
  mixes('Mixes & layouts', Icons.library_music_outlined),
  backup('Backup', Icons.save_alt),
  access('Access limits', Icons.lock_outline),
  data('App data', Icons.storage_outlined),
  appearance('Appearance & controls', Icons.palette_outlined),
  about('About & Support', Icons.info_outline);

  const SettingsSection(this.label, this.icon);
  final String label;
  final IconData icon;
}

/// A page or an action elsewhere in the app that Settings leads to.
class SettingsLink {
  final String label;
  final IconData icon;

  /// Other names that search knows it by.
  final String words;

  /// Where it is in the app, under its name in the results.
  final String? place;

  /// Among the sections: before them, after them, or only for search.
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

enum SettingsLinkPlace { first, last, search }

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

  /// Whether this device may set up the mixer that is open. Null while there
  /// is no mixer, or its host has not said it yet.
  bool? get mixerSetupOpen;
  String? get exclusiveSoloScope;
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

  Future<int> appStorageBytes();

  Future<String?> importMix();
  Future<void> exportMix(LocalMix mix);
  Future<void> deleteMix(LocalMix mix);

  /// The parts that can go to a backup and come back from one now.
  Set<BackupPart> get backupParts;

  /// Why [part] of a backup cannot come back now.
  String? backupPartClosed(BackupPart part);
  Future<void> exportBackup();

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
}

class U4SettingsPage extends StatefulWidget {
  final DesktopIntegration? desktop;
  final SettingsStore store;
  final SettingsSection? initialSection;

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

  /// What went wrong with the server this app belongs to.
  final String serverError;
  final VoidCallback onHome;

  const U4SettingsPage({
    super.key,
    this.initialSection,
    this.place,
    this.desktop,
    required this.store,
    required this.onClose,
    required this.onOpenMixer,
    this.onEditLayout,
    this.links = const [],
    this.serverError = '',
    required this.onHome,
    this.embedded = false,
    this.displayOnly = false,
  });

  @override
  State<U4SettingsPage> createState() => _U4SettingsPageState();
}

/// The sections stand beside the open one.
bool _hasSidebar(Size size) =>
    size.width >= AppDesign.twoColumnBreakpoint ||
    AppDesign.landscapePhone(size);

class _U4SettingsPageState extends State<U4SettingsPage> {
  late final _place = widget.place ?? SettingsPlace();
  SettingsSection get _sel => _place._section;
  SettingsSection? get _page => _place._page;

  final _query = TextEditingController();
  final _target = ValueNotifier<String?>(null);

  /// Sections that were in the list. They stay while the mixer is away, so
  /// that nothing moves under a finger.
  final _listed = <SettingsSection>{};

  /// The sections with something in them, and the open one.
  List<SettingsSection> _sections({required bool wide}) {
    _listed.addAll(SettingsSection.values.where(_offered));
    if (widget.store.mixerSetupOpen == false) {
      _listed.remove(SettingsSection.mixer);
    }
    return [
      for (final section in SettingsSection.values)
        if (section == (wide ? _sel : _page) || _listed.contains(section))
          section,
    ];
  }

  bool _offered(SettingsSection section) => switch (section) {
    SettingsSection.layout => widget.onEditLayout != null,
    SettingsSection.mixer => widget.store.mixerSetupOpen == true,
    SettingsSection.mixes =>
      widget.store.mixes.unavailableReason == null ||
          widget.store.layouts.unavailable == null ||
          widget.store.layouts.hasPrevious,
    SettingsSection.backup => widget.store.mixes.unavailableReason == null,
    _ => true,
  };

  List<_Found> get _found => [
    for (final found in _findSettings(
      _query.text,
      widget.store,
      widget.desktop != null,
      widget.links,
    ))
      if (found.link != null || _offered(found.section)) found,
  ];

  /// The sections, with the links of their kind before and after them.
  List<Widget> _rows({required bool wide}) {
    List<Widget> links(SettingsLinkPlace place) => [
      for (final link in widget.links)
        if (link.row == place)
          _SectionRow(
            icon: link.icon,
            label: link.label,
            quiet: wide,
            chevron: true,
            onTap: link.onOpen,
          ),
    ];
    return [
      ...links(SettingsLinkPlace.first),
      for (final section in _sections(wide: wide))
        _SectionRow(
          icon: section.icon,
          label: section.label,
          quiet: wide,
          selected: wide && section == _sel,
          // Leaves Settings, or opens a page over this one.
          chevron: !wide || section == SettingsSection.layout,
          onTap: () => _select(section),
        ),
      ...links(SettingsLinkPlace.last),
    ];
  }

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

  Widget get _search => _SettingsSearchField(query: _query, onOpen: _openFirst);
  Widget? get _results => _query.text.trim().isEmpty
      ? null
      : _SettingsResults(found: _found, onOpen: _openFound);

  void _select(SettingsSection? section) {
    FocusScope.of(context).unfocus();
    if (section == SettingsSection.layout) {
      if (widget.onEditLayout case final edit?) return edit();
    }
    setState(() {
      _place._page = section;
      if (section != null) _place._section = section;
    });
  }

  void _back() {
    if (_query.text.isNotEmpty) {
      _query.clear();
    } else if (_page == null) {
      widget.onClose();
    } else {
      _select(null);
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
    if (widget.initialSection case final section?) {
      _place._page = _place._section = section;
    }
    // Opened with a mixer this one goes to the mixer itself.
    if (_page == SettingsSection.layout) _place._page = null;
    if (_sel == SettingsSection.layout || !_offered(_sel)) {
      if (_page == _sel) _place._page = null;
      _place._section = SettingsSection.connections;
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
          throw StateError('Access policy changed. Reopen this confirmation.');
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
    final wide = _hasSidebar(MediaQuery.sizeOf(context));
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
              if (widget.displayOnly) {
                return _subpage(SettingsSection.appearance);
              }
              return PopScope(
                canPop: false,
                onPopInvokedWithResult: (didPop, result) {
                  if (didPop) return;
                  if (wide && _query.text.isEmpty) return widget.onClose();
                  if (wide) return _query.clear();
                  _back();
                },
                child: wide
                    ? _tablet()
                    : _paged(
                        _page,
                        _page == null ? _overviewList() : _subpage(_page!),
                      ),
              );
            },
          ),
        ),
      ),
    );
  }

  /// Each section has a scroll position of its own.
  Widget _paged(SettingsSection? section, Widget child) =>
      SizedBox.expand(key: ValueKey<SettingsSection?>(section), child: child);

  Widget _topbar({required String title, required bool showBack}) {
    if (widget.embedded) {
      if (title == 'Settings') return const SizedBox.shrink();
      return SizedBox(
        height: 52,
        child: Row(
          children: [
            // Brings the arrow in line with the text in the panels.
            const SizedBox(width: AppDesign.spaceMd / 2),
            ConsoleIconButton(
              label: 'Settings',
              onPressed: _back,
              child: const Icon(Icons.chevron_left),
            ),
            Expanded(
              child: ConsoleShrink(
                child: Text(
                  title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: AppDesign.text(
                    size: AppDesign.sectionTitle,
                    weight: FontWeight.w600,
                  ),
                ),
              ),
            ),
          ],
        ),
      );
    }
    final wide = _hasSidebar(MediaQuery.sizeOf(context));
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
          if (!wide && showBack) ...[
            _IconBtn(
              tooltip: _page == null
                  ? 'Back to previous screen'
                  : 'Back to Settings',
              onTap: _back,
              child: _SettingsIcon(
                Icons.arrow_back,
                size: 22,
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
          _IconBtn(
            tooltip: 'Close Settings',
            onTap: widget.onClose,
            child: _SettingsIcon(
              Icons.close,
              size: 22,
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
                onHome: widget.onHome,
                search: _search,
                results: _results,
                onQuit: widget.desktop?.requestQuit,
              ),
              Expanded(child: _paged(_sel, _detailScroll(_sel, wide: true))),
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
          padding: const EdgeInsets.all(AppDesign.spaceMd),
          child: _search,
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
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (!widget.embedded) ...[
                        _OverviewBrand(onHome: widget.onHome),
                        const SizedBox(height: AppDesign.spaceXl),
                      ],
                      ConsoleSections(
                        children: _rows(wide: false),
                      ),
                      if (widget.desktop != null) ...[
                        const SizedBox(height: AppDesign.spaceMd),
                        _SettingsQuit(onQuit: widget.desktop!.requestQuit),
                      ],
                    ],
                  ),
                ),
        ),
      ],
    );
  }

  Widget _subpage(SettingsSection s) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _topbar(
          title: widget.displayOnly ? 'Settings' : s.label,
          // There is only one page, and it has a key to close it.
          showBack: !widget.displayOnly,
        ),
        Expanded(child: _detailScroll(s, wide: false)),
      ],
    );
  }

  Widget _detailScroll(SettingsSection section, {required bool wide}) {
    final about = section == SettingsSection.about;
    const padding = EdgeInsets.all(AppDesign.spaceMd);
    return LayoutBuilder(
      builder: (context, viewport) {
        final detail = ConstrainedBox(
          constraints: BoxConstraints(
            maxWidth: wide ? 1200 : double.infinity,
            minHeight: about
                ? (viewport.maxHeight - padding.vertical).clamp(
                    0.0,
                    double.infinity,
                  )
                : 0,
          ),
          child: about
              ? IntrinsicHeight(child: _detail(section))
              : _detail(section),
        );
        return SingleChildScrollView(
          key: PageStorageKey(section),
          padding: padding,
          child: Align(alignment: Alignment.topLeft, child: detail),
        );
      },
    );
  }

  Widget _detail(SettingsSection s) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        switch (s) {
          SettingsSection.layout => const ConsoleStatus(
            label: 'Open a mixer first',
            icon: Icons.view_column_outlined,
          ),
          SettingsSection.mixer => _MixerSetupDetail(store: widget.store),
          SettingsSection.connections => _ConnectionsDetail(
            store: widget.store,
            toast: _showFeedback,
            confirm: _confirm,
          ),
          SettingsSection.mixes => _MixesDetail(
            store: widget.store,
            toast: _showFeedback,
            confirm: _confirm,
            onOpenMixer: widget.onOpenMixer,
          ),
          SettingsSection.backup => _BackupDetail(
            store: widget.store,
            toast: _showFeedback,
          ),
          SettingsSection.access => AccessLimitsDetail(
            store: widget.store.accessLimits,
          ),
          SettingsSection.data => _DataDetail(
            store: widget.store,
            toast: _showFeedback,
            confirm: _confirm,
          ),
          SettingsSection.appearance when widget.displayOnly =>
            _DisplayPreferences(
              store: widget.store,
              prefs: widget.store.prefs,
              ownMix: true,
            ),
          SettingsSection.appearance => _AppearanceDetail(
            desktop: widget.desktop,
            store: widget.store,
            toast: _showFeedback,
          ),
          SettingsSection.about => Expanded(
            child: _AboutDetail(store: widget.store, toast: _showFeedback),
          ),
        },
      ],
    );
  }
}
