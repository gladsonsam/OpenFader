part of 'layout_panel.dart';

/// The buttons someone added, by where they are. Each place ends with a tile
/// that adds one.
class _ButtonsTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  const _ButtonsTab(this.controller, this.gestures);

  static const _height = AppDesign.controlHeight + AppDesign.spaceLg;
  static const _least = AppDesign.touchTarget * 1.75;

  Widget _add(String label, ButtonPlace? place) => _Tile(
    label: label,
    height: _height,
    onTap: () => controller.edit.point(place),
    child: const Icon(Icons.add),
  );

  Widget _tile(ButtonPlace place, CustomButton button, {String? on}) => Builder(
    builder: (anchor) => _Tile(
      label: [
        '${button.action.kind.label} ${button.action.name}',
        if (on != null) 'on $on',
        if (button.hold) 'while held',
      ].join(', '),
      caption:
          button.action.kind != ButtonKind.muteGroup ||
              button.action.name.length > 2
          ? button.action.name
          : 'Group ${button.action.name}',
      height: _height,
      onTap: () => showButtonOptions(anchor, controller, place, button),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        spacing: AppDesign.spaceXs,
        children: [
          Icon(_icon(button.action), size: AppDesign.iconSize),
          if (on != null)
            Flexible(
              child: ConsoleText(
                on,
                role: ConsoleTextRole.caption,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            )
          else if (button.hold)
            const Icon(Icons.touch_app_outlined, size: AppDesign.iconSize),
        ],
      ),
    ),
  );

  bool _mutes(ButtonAction action) =>
      controller.buttonTargets?.targets.any(
        (t) => t.kind == action.kind && t.key == action.target && t.mutes,
      ) ??
      false;

  IconData _icon(ButtonAction action) => switch (action.kind) {
    ButtonKind.effect when _mutes(action) => Icons.volume_off_outlined,
    ButtonKind.mute || ButtonKind.muteGroup => Icons.volume_off_outlined,
    ButtonKind.solo => Icons.headset_outlined,
    ButtonKind.effect => Icons.power_settings_new,
    ButtonKind.tap => Icons.av_timer,
    ButtonKind.page => Icons.layers_outlined,
    ButtonKind.mix => Icons.call_split,
    ButtonKind.scene || ButtonKind.snapshot => Icons.bookmarks_outlined,
  };

  Widget _place(String label, ButtonPlace place) {
    final edit = controller.edit;
    final buttons = edit.buttonsAt(place);
    return _SortTiles(
      gestures: gestures,
      least: _least,
      height: _height,
      keys: [for (final button in buttons) button.id],
      tile: (id) => _tile(
        place,
        buttons.firstWhere(
          (button) => button.id == id,
          orElse: () => buttons.first,
        ),
      ),
      place: (id, to) => edit.sortButton(place, id, to),
      last: _add(label, place),
    );
  }

  @override
  Widget build(BuildContext context) {
    final names = {
      for (final channel in controller.pageOptions) channel.key: channel.name,
    };
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _Heading('On this page'),
        _place('Add to this page', pagePlace),
        const _Heading('In the sidebar'),
        _place('Add to the sidebar', sidebarPlace),
        if (controller.musicianLayout == null) ...[
          const _Heading('On a strip'),
          _Tiles(
            least: _least,
            children: [
              for (final MapEntry(key: strip, value: buttons)
                  in controller.activeLayer.buttons.entries)
                if (strip != pageButtons)
                  for (final button in buttons)
                    _tile(
                      (sidebar: false, strip: strip),
                      button,
                      on: names[strip] ?? strip,
                    ),
              _add('Add to a strip', null),
            ],
          ),
        ],
      ],
    );
  }
}
