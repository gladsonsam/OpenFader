// Settings: tablet sidebar and detail split with a phone overview list and subpages.
// All preferences and mixes use the real services.
// Screens stay constructor-injected so Area A can implement the store.
library;

import 'dart:async';

import 'package:flutter/services.dart';

import '../widgets/inline_feedback.dart';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:url_launcher/url_launcher.dart';

import '../core/access_limits.dart';
import '../core/destination_controls.dart';
import '../core/talkback_gesture.dart';
import '../core/mixer_name.dart';
import '../core/setup_action.dart';
import '../core/stored_lan.dart';
import '../widgets/destination_control_editor.dart';
import '../widgets/mixer_name.dart';
import '../widgets/setup_action_dialog.dart';
import '../widgets/stored_lan.dart';
import 'settings_access.dart';
import 'connection.dart' show MixerType;

import '../settings/mixes.dart';
import '../settings/prefs.dart';
import '../settings/recents.dart';
import '../mixer/components/layers.dart';
import '../mixer/components/strip_sizing.dart';
import '../mixer/mixer_layers.dart';
import '../mixer/surface_layout.dart';
import '../mixer/musician_layout.dart';
import '../mixer/strip_layout.dart';
import '../ui/console.dart';
import '../desktop/desktop_integration.dart';

part 'settings/navigation.dart';
part 'settings/section_widgets.dart';
part 'settings/controls.dart';
part 'settings/connections.dart';
part 'settings/mixer_setup.dart';
part 'settings/talkback.dart';
part 'settings/mixes.dart';
part 'settings/data.dart';
part 'settings/appearance.dart';
part 'settings/surface.dart';
part 'settings/strip_layout.dart';
part 'settings/layers.dart';
part 'settings/about.dart';

enum SettingsSection {
  connections('Connections', Icons.wifi),
  mixer('Mixer setup', Icons.tune),
  mixes('Mixes & backups', Icons.library_music_outlined),
  access('Access limits', Icons.lock_outline),
  data('App data', Icons.storage_outlined),
  appearance('Appearance & controls', Icons.palette_outlined),
  about('About & Support', Icons.info_outline);

  const SettingsSection(this.label, this.icon);
  final String label;
  final IconData icon;
}

typedef _SettingsConfirm = Future<void> Function({
  required String title,
  required String body,
  required String action,
  required Future<void> Function() onConfirm,
});

// Implemented by the shell over prefs, recents, mixes, and platform plugins.
abstract class SettingsStore extends ChangeNotifier {
  PrefsService get prefs;
  AccessLimitsStore get accessLimits;
  RecentMixers get recents;
  LocalMixStore get mixes;
  bool get mixerConnected;
  TalkbackGestureController talkbackGesture(DestinationControlVm control);
  Future<void> setTalkbackMode(TalkbackModePreference mode);
  void cancelTalkback();
  String? get exclusiveSoloScope;
  StoredLanStore get storedLan;
  SetupActionStore get setup;
  MixerNameStore get mixerName;
  List<DestinationControlVm> get mixerSetupControls;
  int get controlAccessEpoch;
  bool mixerSetupControlIsCurrent(DestinationControlVm control);
  Future<String?> setMixerSetupControl(
    DestinationControlVm control,
    double value,
  );

  /// Live channel catalog for the custom-layers editor (master excluded).
  List<LayerChannelOption> get layerChannelOptions;
  MusicianCatalog? layoutCatalog(Iterable<String> keys);
  String? get layerEndpoint;

  /// Selected layer/view for the connected mixer (`layer:<id>` or a bank key).
  String get mixerSelectionKey;
  String get mixerScope;
  Future<void> activateMixerLayer(String id);
  Future<int> appStorageBytes();

  Future<String?> importMix();
  Future<void> exportMix(LocalMix mix);
  Future<void> deleteMix(LocalMix mix);
  Future<String> importBackup();
  Future<void> exportBackup();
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
  final VoidCallback onClose;
  final bool embedded;
  final bool displayOnly;
  final VoidCallback onOpenMixer;
  final VoidCallback onHome;

  const U4SettingsPage({
    super.key,
    this.initialSection,
    this.desktop,
    required this.store,
    required this.onClose,
    required this.onOpenMixer,
    required this.onHome,
    this.embedded = false,
    this.displayOnly = false,
  });

  @override
  State<U4SettingsPage> createState() => _U4SettingsPageState();
}

class _U4SettingsPageState extends State<U4SettingsPage> {
  SettingsSection _sel = SettingsSection.connections;
  SettingsSection? _page;
  bool _forward = true;

  void _select(SettingsSection? section) {
    FocusScope.of(context).unfocus();
    setState(() {
      _forward =
          section != null && (_page == null || section.index > _sel.index);
      _page = section;
      if (section != null) _sel = section;
    });
  }

  void _back() {
    if (_page == null) {
      widget.onClose();
    } else {
      _select(null);
    }
  }

  final _feedback = InlineFeedbackController();
  @override
  void dispose() {
    _feedback.dispose();
    super.dispose();
  }

  @override
  void initState() {
    super.initState();
    _page = widget.initialSection;
    _sel = widget.initialSection ?? SettingsSection.connections;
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
        _showFeedback('Could not complete the action: $error');
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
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
                  if (wide) return widget.onClose();
                  _back();
                },
                child: wide
                    ? _tablet()
                    : _slide(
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

  Widget _slide(SettingsSection? section, Widget child) {
    final key = ValueKey<SettingsSection?>(section);
    final direction = _forward ? 1.0 : -1.0;
    return ClipRect(
      child: AnimatedSwitcher(
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : ConsoleMotion.slide,
        // The outgoing animation runs backwards. Mirror the curve so the
        // two pages stay edge to edge throughout the transition.
        switchInCurve: Curves.easeOutCubic,
        switchOutCurve: Curves.easeOutCubic.flipped,
        transitionBuilder: (page, animation) {
          final leaving = page.key != key;
          return SlideTransition(
            textDirection: Directionality.of(context),
            position: Tween<Offset>(
              begin: Offset(leaving ? -direction : direction, 0),
              end: Offset.zero,
            ).animate(animation),
            child: ExcludeFocus(
              excluding: leaving,
              child: ExcludeSemantics(
                excluding: leaving,
                child: IgnorePointer(ignoring: leaving, child: page),
              ),
            ),
          );
        },
        layoutBuilder: (current, previous) => Stack(
          fit: StackFit.expand,
          children: [if (previous.isNotEmpty) previous.last, ?current],
        ),
        child: KeyedSubtree(key: key, child: child),
      ),
    );
  }

  Widget _topbar({required String title, required bool showBack}) {
    if (widget.embedded) {
      if (title == 'Settings') return const SizedBox.shrink();
      return SizedBox(
        height: 52,
        child: Row(
          children: [
            ConsoleIconButton(
              label: 'Settings',
              onPressed: _back,
              child: const Icon(Icons.chevron_left),
            ),
            Expanded(
              child: Text(
                title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(
                  fontSize: AppDesign.sectionTitle,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
          ],
        ),
      );
    }
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    final palette = ConsolePalette.of(context);
    return Container(
      height: wide ? 104 : 88,
      padding: wide
          ? const EdgeInsets.symmetric(horizontal: 32)
          : const EdgeInsets.fromLTRB(16, 22, 16, 12),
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
            child: Text(
              title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontFamily: AppDesign.font,
                fontSize: wide ? 34 : 22,
                fontWeight: FontWeight.w600,
                color: palette.text,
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
        const SizedBox(height: AppDesign.spaceLg),
        Expanded(
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _Sidebar(
                active: _sel,
                onSelect: _select,
                onHome: widget.onHome,
                onQuit: widget.desktop?.requestQuit,
              ),
              Expanded(child: _slide(_sel, _detailScroll(_sel, wide: true))),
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
        Expanded(
          child: SingleChildScrollView(
            key: const PageStorageKey('settings-overview'),
            padding: const EdgeInsets.fromLTRB(16, 20, 16, 36),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (!widget.embedded) ...[
                  _OverviewBrand(onHome: widget.onHome),
                  const SizedBox(height: AppDesign.spaceXl),
                ],
                for (final s in SettingsSection.values)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 10),
                    child: _OverviewCard(section: s, onTap: () => _select(s)),
                  ),
                if (widget.desktop != null)
                  Align(
                    alignment: Alignment.centerLeft,
                    child: _SettingsQuit(onQuit: widget.desktop!.requestQuit),
                  ),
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
          showBack: true,
        ),
        Expanded(child: _detailScroll(s, wide: false)),
      ],
    );
  }

  Widget _detailScroll(SettingsSection section, {required bool wide}) {
    final about = section == SettingsSection.about;
    final padding = EdgeInsets.fromLTRB(
      wide ? 24 : 16,
      wide ? 20 : 16,
      wide ? 24 : 16,
      wide ? 24 : (about ? 12 : 24),
    );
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
          padding: padding,
          child: Align(alignment: Alignment.topLeft, child: detail),
        );
      },
    );
  }

  Widget _detail(SettingsSection s) {
    return _SettingsLayout(section: s, child: _detailBody(s));
  }

  Widget _detailBody(SettingsSection s) {
    final wide =
        MediaQuery.sizeOf(context).width > AppDesign.settingsSidebarBreakpoint;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (wide)
          Padding(
            padding: const EdgeInsets.only(bottom: 24),
            child: Text(
              s.label,
              style: TextStyle(
                fontFamily: AppDesign.font,
                fontSize: AppDesign.pageTitle,
                height: 1.22,
                fontWeight: FontWeight.w600,
                color: ConsolePalette.of(context).text,
              ),
            ),
          ),
        switch (s) {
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
              first: true,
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
