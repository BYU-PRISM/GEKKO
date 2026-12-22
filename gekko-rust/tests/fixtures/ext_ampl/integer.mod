param int_p1 := 3;
var int_v1 integer >= 0 <= 10 := 1.3;
var int_pick integer >= 0 <= 1 := 0;
var v3 >= 0 := 2.5;
subject to constraint1: (int_v1+((2)*(v3)))<=8.5;
subject to constraint2: v3<=((6)*(int_pick));
subject to constraint3: int_p1<=((int_v1)*(v3));
maximize objective4:((int_v1+v3)-((4)*(int_pick)));
