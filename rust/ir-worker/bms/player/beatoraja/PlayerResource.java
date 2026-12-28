package bms.player.beatoraja;

import com.badlogic.gdx.utils.FloatArray;

import bms.model.BMSModel;
import bms.player.beatoraja.play.BMSPlayerRule;

/** IR worker では使わない。ゲージのクラスをコンパイルするための宣言 */
public abstract class PlayerResource {

	public abstract BMSModel[] getCourseBMSModels();

	public abstract CourseData.CourseDataConstraint[] getConstraint();

	public abstract FloatArray[] getGauge();

	public abstract BMSPlayerRule.ChartParameters getChartRuleParameters();
}
