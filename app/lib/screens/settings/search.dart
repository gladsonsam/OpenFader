part of '../settings.dart';

/// Where Settings was left: the section, and how far each one was scrolled.
class SettingsPlace {
  SettingsSection? _page;
  SettingsSection _section = SettingsSection.connections;
  final _scrolls = PageStorageBucket();
}

/// A setting that search finds. [row] is the label of its row, or the title
/// of its group. [words] are other names for it.
/// A [link] leads out of Settings.
typedef _Found = ({
  SettingsSection section,
  String row,
  String words,
  SettingsLink? link,
});

/// Keep the names here the same as on the pages.
const _settingsRows = <(SettingsSection, List<(String, String)>)>[
  (
    SettingsSection.connections,
    [
      ('Find mixers automatically', 'discover search network'),
      ('Reconnect to the last mixer', 'automatic connect'),
      ('Start on', 'open startup screen'),
      ('Saved mixers', 'recent forget address'),
      ('Available mixer types', 'supported model brand'),
    ],
  ),
  (
    SettingsSection.layout,
    [('Edit mixer', 'layout strips pages bars buttons meters customize')],
  ),
  (SettingsSection.mixer, [('Stored LAN settings', 'network ip address')]),
  (
    SettingsSection.mixes,
    [
      ('Setups', 'layout name person venue'),
      ('Save to a file', 'layout export'),
      ('Share', 'layout send'),
      ('Open a file', 'layout import load'),
      ('Starting layouts', 'front of house monitors template reset default'),
      ('Go back to previous layout', 'undo restore'),
      ('Earlier layouts', 'backup history restore'),
      ('Local mixes', 'import export saved offline'),
      ('Back up changes automatically', 'backup'),
    ],
  ),
  (
    SettingsSection.backup,
    [
      ('Export backup', 'save file copy shows scenes layouts presets mixes'),
      ('Import backup', 'restore add file open'),
    ],
  ),
  (
    SettingsSection.access,
    [('Access limits', 'lock passcode restrict password children')],
  ),
  (
    SettingsSection.data,
    [
      ('App storage', 'size space'),
      ('Clear cache', 'storage free space'),
      ('Forget saved mixers', 'delete recent'),
      ('Reset preferences', 'default settings'),
      ('Delete layouts', 'reset remove'),
      ('Delete local mixes', 'remove'),
      ('Reset all app data', 'erase factory'),
    ],
  ),
  (
    SettingsSection.appearance,
    [
      ('Appearance', 'dark light theme mode night'),
      ('High contrast', 'black white readable sunlight'),
      ('Accent color', 'theme colour'),
      ('Interface size', 'text zoom scale larger smaller'),
      ('Keep screen awake', 'sleep display'),
      ('Refresh rate', 'meter speed'),
      ('Peak hold', 'meter'),
      ('Hold clip indicators', 'meter red'),
      ('Touching a channel name', 'tap double hold gesture rename mute solo'),
      ('Larger fader touch targets', 'big buttons size'),
      ('Select on fader touch', 'channel'),
      ('Follow last solo', 'pfl'),
      ('Same channel on devices', 'follow select sync'),
      ('Exclusive solo', 'pfl one'),
      ('Close to tray', 'desktop window'),
      ('Start at sign-in in the tray', 'desktop login startup'),
    ],
  ),
  (
    SettingsSection.about,
    [
      ('Report a bug', 'support problem issue'),
      ('Request a feature', 'support idea'),
      ('Export diagnostics', 'log support'),
      ('Connection help', 'reconnect appear problem'),
      ('Keyboard', 'keys shortcuts'),
      ('Source code', 'project'),
      ('Contributors', 'project'),
      ('Licences & credits', 'license project'),
    ],
  ),
];

/// The groups in Mixer setup, with what is in them.
Map<String, String> _mixerRows(SettingsStore store) {
  final groups = <String, Set<String>>{};
  for (final control in store.mixerSetupControls) {
    (groups[_mixerSetupGroup(control)] ??= {})
      ..add(control.label)
      ..add(control.targetLabel);
  }
  for (final action in store.setup.setupActions) {
    if (action.id != 'bus_link') groups[action.label] = {action.group};
  }
  return {
    for (final MapEntry(:key, :value) in groups.entries) key: value.join(' '),
  };
}

/// Settings with every word of [query] in them. Names come before other words.
List<_Found> _findSettings(
  String query,
  SettingsStore store,
  bool desktop,
  List<SettingsLink> links,
) {
  final words = query.toLowerCase().split(' ').where((w) => w.isNotEmpty);
  if (words.isEmpty) return const [];
  const onDesktop = {'Close to tray', 'Start at sign-in in the tray'};
  // Without files of its own a browser has none of these.
  const withFiles = {
    'Local mixes',
    'Back up changes automatically',
    'Export backup',
    'Import backup',
    'App storage',
    'Clear cache',
    'Delete local mixes',
    'Export diagnostics',
  };
  const ofLayout = {
    'Setups',
    'Save to a file',
    'Share',
    'Open a file',
    'Starting layouts',
    'Earlier layouts',
  };
  final files = store.mixes.unavailableReason == null;
  final layout = store.layouts.unavailable == null;
  final all = <_Found>[
    for (final link in links)
      (
        section: SettingsSection.about,
        row: link.label,
        words: '${link.words} ${link.place ?? ''}',
        link: link,
      ),
    for (final (section, rows) in _settingsRows) ...[
      if (!rows.any((row) => row.$1 == section.label))
        (section: section, row: section.label, words: '', link: null),
      for (final (row, words) in rows)
        if ((desktop || !onDesktop.contains(row)) &&
            (files || !withFiles.contains(row)) &&
            (layout || !ofLayout.contains(row)) &&
            (row != 'Share' || store.layouts.canShare) &&
            (row != 'Go back to previous layout' ||
                store.layouts.hasPrevious) &&
            (row != 'Earlier layouts' || store.layouts.backups.isNotEmpty) &&
            (row != 'Keyboard' || _KeyboardKeys.useful) &&
            (row != 'Saved mixers' || store.recents.items.isNotEmpty) &&
            (row != 'Stored LAN settings' || store.storedLan.lanOffered) &&
            (row != 'Exclusive solo' || store.exclusiveSoloScope != null))
          (section: section, row: row, words: words, link: null),
      // What this mixer itself can set.
      if (section == SettingsSection.mixer && store.mixerConnected) ...[
        for (final MapEntry(key: row, value: words) in _mixerRows(
          store,
        ).entries)
          (section: section, row: row, words: words, link: null),
      ],
    ],
  ];
  bool named(_Found found) =>
      words.every((word) => found.row.toLowerCase().contains(word));
  return [
    ...all.where(named),
    for (final found in all)
      if (!named(found) &&
          words.every(
            (word) =>
                '${found.row} ${found.words} '
                        '${found.link == null ? found.section.label : ''}'
                    .toLowerCase()
                    .contains(word),
          ))
        found,
  ];
}

class _SettingsSearchField extends StatelessWidget {
  final TextEditingController query;
  final VoidCallback onOpen;
  const _SettingsSearchField({required this.query, required this.onOpen});

  @override
  Widget build(BuildContext context) => TextField(
    controller: query,
    textInputAction: TextInputAction.search,
    onSubmitted: (_) => onOpen(),
    decoration: InputDecoration(
      hintText: 'Search settings',
      prefixIcon: const ConsoleSearchIcon(),
      suffixIcon: query.text.isEmpty
          ? null
          : ConsoleIconButton(
              label: 'Clear search',
              onPressed: query.clear,
              child: const Icon(Icons.close),
            ),
    ),
  );
}

class _SettingsResults extends StatelessWidget {
  final List<_Found> found;
  final ValueChanged<_Found> onOpen;
  const _SettingsResults({required this.found, required this.onOpen});

  @override
  Widget build(BuildContext context) => ListView(
    keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
    padding: EdgeInsets.only(
      bottom: AppDesign.spaceLg + MediaQuery.viewInsetsOf(context).bottom,
    ),
    children: [
      if (found.isEmpty)
        const Padding(
          padding: AppDesign.panelPadding,
          child: ConsoleText('No setting found', tone: ConsoleTextTone.muted),
        ),
      if (found.isNotEmpty)
        ConsoleSections(
          children: [
            for (final entry in found)
              _SectionRow(
                icon: entry.link?.icon ?? entry.section.icon,
                label: entry.row,
                detail: entry.link != null
                    ? entry.link!.place
                    : entry.row == entry.section.label
                    ? null
                    : entry.section.label,
                chevron: true,
                onTap: () => onOpen(entry),
              ),
          ],
        ),
    ],
  );
}

/// The row to show after a search, until it has been shown.
class _SettingsTarget extends InheritedNotifier<ValueNotifier<String?>> {
  const _SettingsTarget({required super.notifier, required super.child});

  static ValueNotifier<String?>? of(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_SettingsTarget>()?.notifier;
}

/// Scrolls to its row and lights it up when search opened it.
class _Findable extends StatefulWidget {
  final String label;

  /// How far the light goes out to each side of a row without an inset.
  final double reach;
  final Widget child;
  const _Findable({required this.label, this.reach = 0, required this.child});

  @override
  State<_Findable> createState() => _FindableState();
}

class _FindableState extends State<_Findable>
    with SingleTickerProviderStateMixin {
  late final _light = AnimationController(
    vsync: this,
    duration: const Duration(seconds: 2),
    value: 1,
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final target = _SettingsTarget.of(context);
    if (target?.value != widget.label) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || target!.value != widget.label) return;
      target.value = null;
      // A tall group starts at the top.
      const title = AppDesign.spaceMd;
      final room =
          (Scrollable.maybeOf(context)?.position.viewportDimension ?? 0) -
          context.size!.height;
      Scrollable.ensureVisible(
        context,
        alignment: room > title * 3 || room == 0 ? .3 : title / room,
      );
      _light.forward(from: 0);
    });
  }

  @override
  void dispose() {
    _light.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: _light,
    child: widget.child,
    builder: (context, child) => Stack(
      clipBehavior: Clip.none,
      fit: StackFit.passthrough,
      children: [
        child!,
        Positioned(
          left: -widget.reach,
          right: -widget.reach,
          top: 0,
          bottom: 0,
          child: IgnorePointer(
            child: DecoratedBox(
              decoration: BoxDecoration(
                borderRadius: AppDesign.radius,
                border: Border.all(
                  width: 2,
                  color: ConsolePalette.of(context).accent.withValues(
                    alpha: 1 - Curves.easeInQuint.transform(_light.value),
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    ),
  );
}
