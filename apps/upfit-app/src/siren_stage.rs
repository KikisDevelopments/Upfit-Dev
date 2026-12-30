//! The stage of the light preview. While the siren pattern plays, the views show the car on a plain dark
//! floor and nothing else: no grid, axes, bone or helper marks and no selection colours, and the car keeps its normal
//! light. Everything is back with the next frame after the playback stops, and it never comes up while a tool that
//! edits in the view is at work. View > Light preview > "Stage view while the pattern plays" switches it off.

use crate::app::State;

/// Is a tool at work that needs its marks in the view?
fn editing(st: &State) -> bool {
    st.selection.mode.is_sub() || st.vpaint.armed || st.vpaint.view != 0 || st.create.tool.is_some() || st.modal.run.is_some() || st.pivot.placing
}

/// Does the next picture show the stage? Kept in `LightingUi::stage_on` for the frame, for what draws after this.
pub fn wanted(st: &State) -> bool {
    let l = &st.lighting;
    l.stage && l.preview && (l.playing || l.stage_hold) && l.sirens_on && !editing(st)
}

/// Radius of the floor against half the diagonal of the car.
pub const FLOOR: f32 = 5.0;
